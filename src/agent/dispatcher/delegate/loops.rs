//! Loop-control phase for `ChatDelegate`.
//! Refreshes prompts and tool availability per iteration, dispatches the
//! three-phase tool pipeline, and preserves the stop/max-iteration semantics
//! expected by the shared agentic loop.

use crate::agent::agentic_loop::{LoopOutcome, LoopSignal, NativeLoopDelegate, TextAction};
use crate::agent::session::ThreadState;
use crate::channels::StatusUpdate;
use crate::error::Error;
use crate::llm::{ChatMessage, Reasoning, ReasoningContext};

use super::ChatDelegate;
use crate::agent::dispatcher::types::{compact_messages_for_retry, strip_internal_tool_call_text};

impl<'a> NativeLoopDelegate for ChatDelegate<'a> {
    async fn check_signals(&self) -> LoopSignal {
        let sess = self.session.lock().await;
        if let Some(thread) = sess.threads.get(&self.thread_id)
            && thread.state == ThreadState::Interrupted
        {
            return LoopSignal::Stop;
        }
        LoopSignal::Continue
    }

    async fn before_llm_call(
        &self,
        reason_ctx: &mut ReasoningContext,
        iteration: usize,
    ) -> Option<LoopOutcome> {
        // Inject a nudge message when approaching the iteration limit so the
        // LLM is aware it should produce a final answer on the next turn.
        if iteration == self.nudge_at {
            reason_ctx.messages.push(ChatMessage::system(
                "You are approaching the tool call limit. \
                 Provide your best final answer on the next response \
                 using the information you have gathered so far. \
                 Do not call any more tools.",
            ));
        }

        let force_text = iteration >= self.force_text_at;

        // Refresh tool definitions each iteration so newly built tools become
        // visible. The definitions and their implementations come from one
        // registry read: resolving names separately would let a replacement
        // land between the two and be advertised under the old definition.
        let advertised_defs = self.agent.tools().tool_definitions_with_impls().await;
        let definitions: Vec<crate::llm::ToolDefinition> = advertised_defs
            .iter()
            .map(|(definition, _)| definition.clone())
            .collect();

        // Apply trust-based tool attenuation based on active skills.
        let attenuation = crate::skills::attenuate_tools(&definitions, &self.active_skills);
        if !self.active_skills.is_empty() {
            tracing::debug!(
                min_trust = %attenuation.min_trust,
                tools_available = attenuation.tools.len(),
                tools_removed = attenuation.removed_tools.len(),
                removed = ?attenuation.removed_tools,
                explanation = %attenuation.explanation,
                "Tool attenuation applied"
            );
        }
        // Snapshot the implementations, not only the names: authority is issued
        // only for the exact objects the model was offered, so a replacement
        // under the same name cannot run behind this turn.
        let offered: std::collections::HashSet<&str> = attenuation
            .tools
            .iter()
            .map(|definition| definition.name.as_str())
            .collect();
        let advertised: std::collections::HashMap<String, std::sync::Arc<dyn crate::tools::Tool>> =
            advertised_defs
                .into_iter()
                .filter(|(definition, _)| offered.contains(definition.name.as_str()))
                .map(|(definition, tool)| (definition.name, tool))
                .collect();
        *self
            .advertised_tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = advertised;

        // Update context for this iteration
        reason_ctx.available_tools = attenuation.tools;
        reason_ctx.system_prompt = Some(if force_text {
            self.cached_prompt_no_tools.clone()
        } else {
            self.cached_prompt.clone()
        });
        reason_ctx.force_text = force_text;

        if force_text {
            tracing::info!(
                iteration,
                "Forcing text-only response (iteration limit reached)"
            );
        }

        let _ = self
            .agent
            .channels
            .send_status(
                &self.message.channel,
                StatusUpdate::Thinking("Calling LLM...".into()),
                &self.message.metadata,
            )
            .await;

        None
    }

    async fn call_llm(
        &self,
        reasoning: &Reasoning,
        reason_ctx: &mut ReasoningContext,
        iteration: usize,
    ) -> Result<crate::llm::RespondOutput, Error> {
        // Enforce cost guardrails before the LLM call
        if let Err(limit) = self.agent.cost_guard().check_allowed().await {
            return Err(crate::error::LlmError::InvalidResponse {
                provider: "agent".to_string(),
                reason: limit.to_string(),
            }
            .into());
        }

        let output = match reasoning.respond_with_tools(reason_ctx).await {
            Ok(output) => output,
            Err(crate::error::LlmError::ContextLengthExceeded { used, limit }) => {
                tracing::warn!(
                    used,
                    limit,
                    iteration,
                    "Context length exceeded, compacting messages and retrying"
                );

                // Compact messages in place and retry
                reason_ctx.messages = compact_messages_for_retry(&reason_ctx.messages);

                // When force_text, clear tools to further reduce token count
                if reason_ctx.force_text {
                    reason_ctx.available_tools.clear();
                }

                let retry_result: Result<crate::llm::RespondOutput, crate::error::LlmError> =
                    reasoning.respond_with_tools(reason_ctx).await;
                retry_result.map_err(|retry_err| {
                    tracing::error!(
                        original_used = used,
                        original_limit = limit,
                        retry_error = %retry_err,
                        "Retry after auto-compaction also failed"
                    );
                    crate::error::Error::from(retry_err)
                })?
            }
            Err(e) => return Err(e.into()),
        };

        // Record cost and track token usage
        let model_name = self.agent.llm().active_model_name();
        let read_discount = self.agent.llm().cache_read_discount();
        let write_multiplier = self.agent.llm().cache_write_multiplier();
        let call_cost = self
            .agent
            .cost_guard()
            .record_llm_call(
                &model_name,
                output.usage.input_tokens,
                output.usage.output_tokens,
                output.usage.cache_read_input_tokens,
                output.usage.cache_creation_input_tokens,
                read_discount,
                write_multiplier,
                Some(self.agent.llm().cost_per_token()),
            )
            .await;
        tracing::debug!(
            "LLM call used {} input + {} output tokens (${:.6})",
            output.usage.input_tokens,
            output.usage.output_tokens,
            call_cost,
        );

        Ok(output)
    }

    async fn handle_text_response(
        &self,
        text: &str,
        _reason_ctx: &mut ReasoningContext,
    ) -> TextAction {
        // Strip internal "[Called tool ...]" text that can leak when
        // provider flattening (e.g. NEAR AI) converts tool_calls to
        // plain text and the LLM echoes it back.
        let sanitized = strip_internal_tool_call_text(text);
        TextAction::Return(LoopOutcome::Response(sanitized))
    }

    async fn execute_tool_calls(
        &self,
        tool_calls: Vec<crate::llm::ToolCall>,
        content: Option<String>,
        reason_ctx: &mut ReasoningContext,
    ) -> Result<Option<LoopOutcome>, Error> {
        super::tool_exec::execute_tool_calls(self, tool_calls, content, reason_ctx).await
    }
}
