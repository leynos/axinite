//! Mediation of one guest callback.

use super::*;

/// One mediated callback, with the caller context and deadline it runs under.
struct Mediation<'a, 'b> {
    request: CallRequest<'a>,
    job_ctx: &'b JobContext,
    deadline: Option<tokio::time::Instant>,
}

impl BrokerContext {
    /// Answers one callback on behalf of `job_ctx`.
    ///
    /// Membership, pinned identity, schema and approval are checked before
    /// dispatch. A hook may rewrite the arguments; when it does, every check
    /// is repeated against the rewritten call before anything executes.
    ///
    /// # Parameters
    ///
    /// - `name`: the tool the guest asked for.
    /// - `arguments`: the guest-supplied arguments.
    /// - `job_ctx`: the caller and job the callback runs for.
    ///
    /// # Returns
    ///
    /// The tool's result as JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`BrokerDenial`] when the call is refused. A refusal before
    /// dispatch performs no side effect.
    pub async fn mediate(
        &self,
        name: &str,
        arguments: &Value,
        job_ctx: &JobContext,
    ) -> Result<Value, BrokerDenial> {
        self.mediate_until(CallRequest { name, arguments }, job_ctx, None)
            .await
    }

    /// Answers one callback, refusing to dispatch once `deadline` has passed.
    ///
    /// The caller's overall timeout cannot be relied on for this: the run
    /// future and its timeout are polled together, so an already-ready
    /// callback could dispatch on the poll where the deadline also expires.
    /// The check here sits after every awaited check and immediately before
    /// the tool runs.
    ///
    /// # Parameters
    ///
    /// - `request`: the tool name and the guest-supplied arguments.
    /// - `job_ctx`: the caller and job the callback runs for.
    /// - `deadline`: the run's absolute deadline; `None` disables the check.
    ///
    /// # Returns
    ///
    /// The tool's result as JSON.
    ///
    /// # Errors
    ///
    /// Returns a [`BrokerDenial`] when the call is refused or the deadline has
    /// elapsed. A refusal before dispatch performs no side effect.
    pub async fn mediate_until(
        &self,
        request: CallRequest<'_>,
        job_ctx: &JobContext,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Value, BrokerDenial> {
        let name = request.name;
        let selected = self.table.index_of(name).is_some();
        let call_index = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let result = self
            .mediate_checked(Mediation {
                request,
                job_ctx,
                deadline,
            })
            .await;
        if let Err(denial) = &result {
            let tool = selected.then_some(name);
            crate::tools::monty::telemetry::broker_denied(tool, denial.code, call_index);
        }
        result
    }

    /// The checks and dispatch behind one mediated callback.
    async fn mediate_checked(&self, mediation: Mediation<'_, '_>) -> Result<Value, BrokerDenial> {
        let Mediation {
            request,
            job_ctx,
            deadline,
        } = mediation;
        let CallRequest { name, arguments } = request;
        if name == "exec_code" {
            return Err(BrokerDenial::new(
                DenialCode::RecursionDenied,
                "exec_code cannot be called from guest code",
            ));
        }
        let index = self
            .table
            .index_of(name)
            .ok_or_else(|| BrokerDenial::new(DenialCode::NotAllowed, "tool is not selected"))?;
        if !self.table.admits(index) {
            return Err(BrokerDenial::new(
                DenialCode::NotAllowed,
                "tool is outside the run's capability view",
            ));
        }
        if !arguments.is_object() {
            return Err(BrokerDenial::new(
                DenialCode::ContractError,
                "tool arguments must be a JSON object",
            ));
        }

        let arguments = self.run_hooks(name, arguments).await?;
        let callback = Callback {
            name,
            index,
            arguments: &arguments,
            job_ctx,
        };
        self.check_and_dispatch(&callback, deadline).await
    }

    async fn check_and_dispatch(
        &self,
        callback: &Callback<'_>,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Value, BrokerDenial> {
        let Callback {
            name,
            index,
            arguments,
            ..
        } = *callback;
        let entry = self
            .table
            .entries()
            .get(index)
            .ok_or_else(|| BrokerDenial::new(DenialCode::NotAllowed, "tool is not selected"))?;

        // A tool replaced after selection is not the tool the caller
        // authorized. Refuse rather than silently run the new implementation.
        let current = self.services.tools.get(name).await.ok_or_else(|| {
            BrokerDenial::new(DenialCode::PolicyDenied, "tool is no longer registered")
        })?;
        if !Arc::ptr_eq(entry.tool(), &current) {
            return Err(BrokerDenial::new(
                DenialCode::PolicyDenied,
                "tool identity changed after selection",
            ));
        }

        if let Some(denial) = approval_denial(
            entry.tool().as_ref(),
            name,
            arguments,
            &self.services.policy,
        ) {
            return Err(denial);
        }

        validate_arguments(entry.schema(), arguments).map_err(|error| {
            BrokerDenial::new(
                DenialCode::ContractError,
                format!(
                    "arguments do not match the tool schema: {}: {}",
                    error.field, error.message
                ),
            )
        })?;

        // Last check before the effect: the hook and registry awaits above
        // may have consumed the remaining budget.
        if deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
            return Err(BrokerDenial::new(
                DenialCode::ToolFailed,
                "run deadline elapsed before dispatch",
            ));
        }

        self.dispatch(entry.tool().as_ref(), callback).await
    }

    async fn run_hooks(&self, name: &str, arguments: &Value) -> Result<Value, BrokerDenial> {
        let Some(hooks) = &self.services.hooks else {
            return Ok(arguments.clone());
        };
        let sensitive = self
            .table
            .index_of(name)
            .and_then(|index| self.table.entries().get(index))
            .map_or_else(Vec::new, |entry| {
                entry
                    .tool()
                    .sensitive_params()
                    .iter()
                    .map(|name| (*name).to_string())
                    .collect()
            });
        let borrowed: Vec<&str> = sensitive.iter().map(String::as_str).collect();
        let event = HookEvent::ToolCall {
            tool_name: name.to_string(),
            parameters: redact_params(arguments, &borrowed),
            user_id: self.services.policy.user_id.clone(),
            context: self.services.policy.hook_context.clone(),
        };
        match hooks.run(&event).await {
            Ok(HookOutcome::Continue {
                modified: Some(rewritten),
            }) => restore_sensitive(rewritten.as_str(), arguments, &borrowed),
            Ok(HookOutcome::Reject { .. }) => Err(BrokerDenial::new(
                DenialCode::PolicyDenied,
                "tool call rejected by hook",
            )),
            Ok(_) => Ok(arguments.clone()),
            Err(_) => Err(BrokerDenial::new(
                DenialCode::PolicyDenied,
                "tool call blocked by hook policy",
            )),
        }
    }

    async fn dispatch(
        &self,
        tool: &dyn Tool,
        callback: &Callback<'_>,
    ) -> Result<Value, BrokerDenial> {
        let Callback {
            name,
            arguments,
            job_ctx,
            ..
        } = *callback;
        let output =
            execute_resolved_tool_with_safety(tool, &self.services.safety, arguments, job_ctx)
                .await
                .map_err(|error| {
                    let message = self
                        .services
                        .safety
                        .sanitize_tool_output(name, &error.to_string())
                        .content;
                    // The tool ran and failed; an error does not prove that
                    // it had no effect, so the denial is post-dispatch.
                    BrokerDenial::new(DenialCode::ToolFailed, message).after_dispatch()
                })?;

        let sanitized = self.services.safety.sanitize_tool_output(name, &output);
        let value = serde_json::from_str::<Value>(&sanitized.content)
            .unwrap_or(Value::String(sanitized.content));
        let size = serde_json::to_vec(&value)
            .map_err(|_| BrokerDenial::new(DenialCode::ContractError, "tool result is not JSON"))?
            .len();
        if size > MAX_BROKER_RESULT_BYTES {
            return Err(BrokerDenial::new(
                DenialCode::ContractError,
                "tool result exceeds the callback frame limit",
            )
            .after_dispatch());
        }
        Ok(value)
    }
}
