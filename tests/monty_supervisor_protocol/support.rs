//! Stubs and `/proc` probes for the lifecycle witnesses.

use std::path::Path;

use axinite::channels::{
    IncomingMessage, MessageStream, NativeChannel, OutgoingResponse, StatusUpdate,
};
use axinite::error::ChannelError;
use axinite::llm::{
    CompletionRequest, CompletionResponse, NativeLlmProvider, ToolCompletionRequest,
    ToolCompletionResponse,
};
use serde_json::Value;

/// A provider stub: these witnesses never run an LLM turn.
#[derive(Debug, Default)]
pub(super) struct IdleLlm;

impl NativeLlmProvider for IdleLlm {
    fn model_name(&self) -> &str {
        "idle"
    }

    fn cost_per_token(&self) -> (rust_decimal::Decimal, rust_decimal::Decimal) {
        (rust_decimal::Decimal::ZERO, rust_decimal::Decimal::ZERO)
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, axinite::error::LlmError> {
        Ok(CompletionResponse::default())
    }

    async fn complete_with_tools(
        &self,
        _request: ToolCompletionRequest,
    ) -> Result<ToolCompletionResponse, axinite::error::LlmError> {
        Ok(ToolCompletionResponse::default())
    }
}

/// One channel whose message stream the test sends `/quit` through.
pub(super) struct QuitChannel {
    rx: tokio::sync::Mutex<Option<tokio::sync::mpsc::Receiver<IncomingMessage>>>,
}

impl QuitChannel {
    pub(super) fn new(rx: tokio::sync::mpsc::Receiver<IncomingMessage>) -> Self {
        Self {
            rx: tokio::sync::Mutex::new(Some(rx)),
        }
    }
}

impl NativeChannel for QuitChannel {
    fn name(&self) -> &str {
        "shutdown-witness"
    }

    async fn start(&self) -> Result<MessageStream, ChannelError> {
        let rx = self
            .rx
            .lock()
            .await
            .take()
            .ok_or_else(|| ChannelError::StartupFailed {
                name: "shutdown-witness".to_string(),
                reason: "start() already called".to_string(),
            })?;
        Ok(Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx)))
    }

    async fn respond(
        &self,
        _msg: &IncomingMessage,
        _response: OutgoingResponse,
    ) -> Result<(), ChannelError> {
        Ok(())
    }

    async fn send_status(
        &self,
        _status: StatusUpdate,
        _metadata: &Value,
    ) -> Result<(), ChannelError> {
        Ok(())
    }

    async fn health_check(&self) -> Result<(), ChannelError> {
        Ok(())
    }
}

/// Poll `condition` until it holds or `limit` passes.
pub(super) async fn wait_for(
    limit: std::time::Duration,
    mut condition: impl FnMut() -> bool,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if condition() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("condition not met before the deadline".to_string());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Whether a process entry still exists in `/proc`.
pub(super) fn process_exists(pid: u32) -> bool {
    std::fs::metadata(format!("/proc/{pid}")).is_ok()
}

/// The parent PID recorded in a `/proc/<pid>/stat` line.
///
/// The format is `pid (comm) state ppid ...`; the comm field may contain
/// spaces or parentheses, so the fields are split after the last `)`.
fn parent_pid(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(1))
        .and_then(|ppid| ppid.parse().ok())
}

/// Whether a `/proc` entry is a child of this process.
fn is_own_child(entry: &std::fs::DirEntry) -> bool {
    std::fs::read_to_string(entry.path().join("stat"))
        .ok()
        .and_then(|stat| parent_pid(&stat))
        .is_some_and(|ppid| ppid == std::process::id())
}

/// Whether a `/proc` entry runs `helper`.
fn runs_helper(entry: &std::fs::DirEntry, helper: &Path) -> bool {
    std::fs::read_link(entry.path().join("exe"))
        .ok()
        .and_then(|exe| std::fs::canonicalize(exe).ok())
        .is_some_and(|exe| exe == helper)
}

/// This process's own child processes running `helper`.
///
/// The scan is scoped by parent PID: an unrelated test running the same
/// helper concurrently is not this test's child, and counting it would make
/// a correct shutdown look like a leak.
pub(super) fn helper_children(helper: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| is_own_child(entry) && runs_helper(entry, helper))
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}
