//! Delegate layer split into loop control, approval helpers, and the active
//! tool-execution pipeline.

use std::sync::Arc;

use tokio::sync::Mutex;
use uuid::Uuid;

use crate::agent::Agent;
use crate::agent::session::Session;
use crate::channels::IncomingMessage;
use crate::context::JobContext;

/// Chat dispatcher delegate used by the agentic loop (internal).
///
/// Responsibilities (per iteration):
/// - Refresh the active system prompt and available tools.
/// - Call the LLM with tool definitions and handle context-length retries.
/// - Preflight tool calls (hooks + approval), then execute runnable calls
///   inline or in parallel, preserving original order during post-flight.
/// - Record tool outcomes in the thread, emit statuses, detect auth/image
///   sentinels, and fold `tool_result` messages back into the reasoning context.
///
/// Notes:
/// - This type is crate-internal and not a public API surface.
/// - Status-send failures are swallowed by design (non-blocking UI updates).
pub(super) struct ChatDelegate<'a> {
    pub(super) agent: &'a Agent,
    pub(super) session: Arc<Mutex<Session>>,
    pub(super) thread_id: Uuid,
    pub(super) message: &'a IncomingMessage,
    pub(super) job_ctx: JobContext,
    /// The implementations advertised to the model this iteration, by name.
    ///
    /// The name set alone cannot identify a tool: the registry may replace an
    /// entry under the same name after advertisement. `exec_code` authority is
    /// issued only for these exact implementations.
    pub(super) advertised_tools:
        std::sync::Mutex<std::collections::HashMap<String, Arc<dyn crate::tools::Tool>>>,
    pub(super) active_skills: Vec<crate::skills::LoadedSkill>,
    pub(super) cached_prompt: String,
    pub(super) cached_prompt_no_tools: String,
    pub(super) nudge_at: usize,
    pub(super) force_text_at: usize,
    pub(super) user_tz: chrono_tz::Tz,
}

mod loops;

#[cfg(test)]
pub(in crate::agent::dispatcher) mod preflight;

mod tool_exec;

#[cfg(test)]
impl ChatDelegate<'_> {
    /// Exercise the production image-sentinel handler from the tests.
    pub(in crate::agent::dispatcher) async fn maybe_emit_image_sentinel(
        &self,
        tool_name: &str,
        output: &str,
    ) -> bool {
        tool_exec::postflight::maybe_emit_image_sentinel(self, tool_name, output).await
    }
}
