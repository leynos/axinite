//! Process lifecycle of the Monty supervisor against the real helper.

use super::*;
use axinite::agent::cost_guard::{CostGuard, CostGuardConfig};
use axinite::agent::task::{NativeTaskHandler, Task, TaskContext, TaskOutput};
use axinite::agent::{Agent, AgentDeps, Scheduler};
use axinite::channels::{
    ChannelManager, IncomingMessage, MessageStream, NativeChannel, OutgoingResponse, StatusUpdate,
};
use axinite::config::{AgentConfig, SafetyConfig, SkillsConfig};
use axinite::context::{ContextManager, JobContext};
use axinite::error::{ChannelError, Error};
use axinite::hooks::HookRegistry;
use axinite::llm::{
    CompletionRequest, CompletionResponse, LlmProvider, NativeLlmProvider, ToolCompletionRequest,
    ToolCompletionResponse,
};
use axinite::safety::SafetyLayer;
use axinite::tools::ToolRegistry;
use serde_json::Value;

/// A provider stub: this witness never runs an LLM turn.
#[derive(Debug, Default)]
struct IdleLlm;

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
struct QuitChannel {
    rx: tokio::sync::Mutex<Option<tokio::sync::mpsc::Receiver<IncomingMessage>>>,
}

impl QuitChannel {
    fn new(rx: tokio::sync::mpsc::Receiver<IncomingMessage>) -> Self {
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
async fn wait_for(limit: Duration, mut condition: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if condition() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("condition not met before the deadline".to_string());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether a process entry still exists in `/proc`.
fn process_exists(pid: u32) -> bool {
    std::fs::metadata(format!("/proc/{pid}")).is_ok()
}

/// This process's own child processes running `helper`.
///
/// The scan is scoped by parent PID: an unrelated test running the same
/// helper concurrently is not this test's child, and counting it would make
/// a correct shutdown look like a leak.
fn helper_children(helper: &std::path::Path) -> Vec<u32> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // The stat format is `pid (comm) state ppid ...`; the comm field may
        // contain spaces or parentheses, so split after the last `)`.
        let Some(ppid) = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1))
            .and_then(|ppid| ppid.parse::<u32>().ok())
        else {
            continue;
        };
        if ppid != std::process::id() {
            continue;
        }
        let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        if std::fs::canonicalize(exe).is_ok_and(|exe| exe == helper) {
            found.push(pid);
        }
    }
    found
}

/// Cancelling a run reaps the helper while the parent keeps running.
///
/// The application cancels job tasks during graceful shutdown while the
/// runtime stays alive; aborting the run future is that cancellation. The
/// exact helper PIDs observed before the abort must disappear from `/proc`
/// before the admission slot returns, so no helper process outlives the
/// cancellation in the parent's process tree.
#[tokio::test]
async fn a_cancelled_run_reaps_the_helper_while_the_parent_runs() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let helper = std::fs::canonicalize(helper).expect("canonical helper path");
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let permits = Arc::new(Semaphore::new(1));
    let supervisor = Supervisor::with_pool(HelperProgram::at(&helper), Arc::clone(&permits));
    let running = tokio::spawn({
        let ctx = ctx.clone();
        let broker = Arc::clone(&broker);
        async move {
            supervisor
                .run(
                    RunRequest {
                        code: "while True:\n    pass".to_string(),
                        ..request("cancelled")
                    },
                    &broker,
                    &ctx,
                )
                .await
        }
    });

    let mut children = Vec::new();
    wait_for(Duration::from_secs(10), || {
        children = helper_children(&helper);
        !children.is_empty()
    })
    .await
    .expect("the helper never started");

    running.abort();
    let _ = running.await;

    wait_for(Duration::from_secs(10), || {
        helper_children(&helper).is_empty() && children.iter().all(|pid| !process_exists(*pid))
    })
    .await
    .expect("the cancelled helper was not reaped");
    wait_for(Duration::from_secs(5), || permits.available_permits() == 1)
        .await
        .expect("the reaped helper did not return its admission slot");
}

/// A background task that runs the real helper until the scheduler stops it.
struct GuestSupervisor {
    helper: std::path::PathBuf,
    permits: Arc<Semaphore>,
    broker: Arc<axinite::tools::monty::broker::BrokerContext>,
    job_ctx: JobContext,
}

impl NativeTaskHandler for GuestSupervisor {
    async fn run(&self, _ctx: TaskContext) -> Result<TaskOutput, Error> {
        let supervisor =
            Supervisor::with_pool(HelperProgram::at(&self.helper), Arc::clone(&self.permits));
        let _ = supervisor
            .run(
                RunRequest {
                    code: "while True:\n    pass".to_string(),
                    ..request("shutdown")
                },
                &self.broker,
                &self.job_ctx,
            )
            .await;
        Ok(TaskOutput::new(json!({"stopped": true}), Duration::ZERO))
    }

    fn description(&self) -> &str {
        "runs the real Monty helper until the scheduler stops it"
    }
}

fn scheduler_config() -> AgentConfig {
    AgentConfig {
        name: "monty-shutdown-witness".to_string(),
        max_parallel_jobs: 1,
        job_timeout: Duration::from_secs(30),
        stuck_threshold: Duration::from_secs(300),
        repair_check_interval: Duration::from_secs(3600),
        max_repair_attempts: 0,
        use_planning: false,
        session_idle_timeout: Duration::from_secs(3600),
        allow_local_tools: true,
        max_cost_per_day_cents: None,
        max_actions_per_hour: None,
        max_tool_iterations: 10,
        auto_approve_tools: true,
        default_timezone: "UTC".to_string(),
        max_tokens_per_job: 0,
    }
}

/// The application's shutdown call stops a running helper and observes its reap.
///
/// `Agent::run` reaches `shutdown_channels`, whose `Scheduler::stop_all` aborts
/// the running sub-task handles. The aborted task drops the `exec_code` run
/// future while the runtime is still alive, so the helper must be killed, its
/// exact `/proc` entry observed gone, and its admission slot returned before
/// the scheduler reports the shutdown complete.
#[tokio::test]
async fn scheduler_shutdown_reaps_a_running_helper() {
    let Some(helper) = require_helper() else {
        return;
    };
    let helper = std::fs::canonicalize(helper).expect("canonical helper path");
    let job_ctx = context_with(vec![], &[]).await;
    let broker = job_ctx.monty_broker().expect("broker");
    let permits = Arc::new(Semaphore::new(1));
    let scheduler = Scheduler::new(
        scheduler_config(),
        Arc::new(ContextManager::new(5)),
        Arc::new(IdleLlm) as Arc<dyn LlmProvider>,
        Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        Arc::new(ToolRegistry::new()),
        None,
        Arc::new(HookRegistry::default()),
    );
    scheduler
        .spawn_subtask(
            uuid::Uuid::new_v4(),
            Task::Background {
                id: uuid::Uuid::new_v4(),
                handler: Arc::new(GuestSupervisor {
                    helper: helper.clone(),
                    permits: Arc::clone(&permits),
                    broker,
                    job_ctx,
                }),
            },
        )
        .await
        .expect("the shutdown witness should be scheduled");

    let mut children = Vec::new();
    wait_for(Duration::from_secs(10), || {
        children = helper_children(&helper);
        !children.is_empty()
    })
    .await
    .expect("the helper never started");

    scheduler.stop_all().await;

    assert!(
        children.iter().all(|pid| !process_exists(*pid)),
        "helper PIDs still exist when stop_all returned: {children:?}"
    );
    assert_eq!(
        permits.available_permits(),
        1,
        "the admission slot must be returned before stop_all returns"
    );
}

/// `Agent::run`'s shutdown reaps a helper started through the scheduler.
///
/// The agent's message loop exits when every channel stream ends, then
/// `shutdown_channels` calls `Scheduler::stop_all`, which aborts the running
/// sub-task. The exact helper PID recorded before that shutdown must be gone
/// from `/proc` — and its admission slot returned — before the agent returns.
#[tokio::test]
async fn agent_run_shutdown_reaps_a_running_helper() {
    let Some(helper) = require_helper() else {
        return;
    };
    let helper = std::fs::canonicalize(helper).expect("canonical helper path");
    let job_ctx = context_with(vec![], &[]).await;
    let broker = job_ctx.monty_broker().expect("broker");
    let permits = Arc::new(Semaphore::new(1));

    // `/quit` ends the agent's message loop through the same graceful
    // shutdown path as Ctrl+C or every channel stream ending.
    let (sender, receiver) = tokio::sync::mpsc::channel(4);
    let channels = Arc::new(ChannelManager::new());
    channels.add(Box::new(QuitChannel::new(receiver))).await;

    let deps = AgentDeps {
        store: None,
        llm: Arc::new(IdleLlm) as Arc<dyn LlmProvider>,
        cheap_llm: None,
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        tools: Arc::new(ToolRegistry::new()),
        workspace: None,
        extension_manager: None,
        skill_registry: None,
        skill_catalog: None,
        skills_config: SkillsConfig::default(),
        hooks: Arc::new(HookRegistry::default()),
        cost_guard: Arc::new(CostGuard::new(CostGuardConfig::default())),
        sse_tx: None,
        http_interceptor: None,
        transcription: None,
        document_extraction: None,
    };
    let agent = Agent::new(
        scheduler_config(),
        deps,
        channels,
        None,
        None,
        None,
        None,
        None,
    );
    agent
        .scheduler()
        .spawn_subtask(
            uuid::Uuid::new_v4(),
            Task::Background {
                id: uuid::Uuid::new_v4(),
                handler: Arc::new(GuestSupervisor {
                    helper: helper.clone(),
                    permits: Arc::clone(&permits),
                    broker,
                    job_ctx,
                }),
            },
        )
        .await
        .expect("the shutdown witness should be scheduled");

    let mut children = Vec::new();
    wait_for(Duration::from_secs(10), || {
        children = helper_children(&helper);
        !children.is_empty()
    })
    .await
    .expect("the helper never started");

    sender
        .send(IncomingMessage::new("shutdown-witness", "user-1", "/quit"))
        .await
        .expect("the quit message should be queued");

    agent
        .run()
        .await
        .expect("the agent should shut down cleanly");

    assert!(
        children.iter().all(|pid| !process_exists(*pid)),
        "helper PIDs still exist when Agent::run returned: {children:?}"
    );
    assert_eq!(
        permits.available_permits(),
        1,
        "the admission slot must be returned before Agent::run returns"
    );
}
