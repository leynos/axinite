//! Image sentinel tests.
//!
//! Every test drives the production `ChatDelegate::maybe_emit_image_sentinel`
//! through a real `ChannelManager` with a `StubChannel`, verifying that SSE
//! status events are emitted or skipped correctly. An earlier set of inline
//! tests replicated the JSON extraction instead of calling it, so it could
//! pass while the production path regressed.

use crate::test_support::ExpectValid;
use std::sync::Arc;

use rstest::{fixture, rstest};

use crate::channels::StatusUpdate;
use crate::context::JobContext;
use crate::testing::StubChannel;

use super::*;

/// Build a minimal `Agent` wired to a `ChannelManager` with a registered stub.
fn build_agent_with_stub_channel(channels: Arc<ChannelManager>) -> Agent {
    Agent::new(
        make_agent_config(10, true),
        make_agent_deps(Arc::new(MockLlmProvider::static_ok()), false),
        channels,
        None,
        None,
        None,
        Some(Arc::new(ContextManager::new(1))),
        None,
    )
}

async fn new_stubbed_channels(
    name: &str,
) -> (
    Arc<ChannelManager>,
    Arc<std::sync::Mutex<Vec<StatusUpdate>>>,
) {
    let (stub, _sender) = StubChannel::new(name);
    let statuses = stub.captured_statuses_handle();
    let channels = Arc::new(ChannelManager::new());
    channels.add(Box::new(stub)).await;
    (channels, statuses)
}

fn make_delegate<'a>(
    agent: &'a Agent,
    session: Arc<Mutex<Session>>,
    message: &'a IncomingMessage,
) -> super::super::delegate::ChatDelegate<'a> {
    super::super::delegate::ChatDelegate {
        agent,
        session,
        thread_id: uuid::Uuid::new_v4(),
        message,
        job_ctx: JobContext::with_user(&message.user_id, &message.channel, "test session"),
        advertised_tools: std::sync::Mutex::new(std::collections::HashMap::new()),
        active_skills: vec![],
        cached_prompt: String::new(),
        cached_prompt_no_tools: String::new(),
        nudge_at: 0,
        force_text_at: 0,
        user_tz: chrono_tz::UTC,
    }
}

fn sentinel_json(data: Option<&str>, path: Option<&str>) -> String {
    let mut sentinel = serde_json::Map::from_iter([(
        "type".to_string(),
        serde_json::Value::String("image_generated".to_string()),
    )]);
    if let Some(data) = data {
        sentinel.insert(
            "data".to_string(),
            serde_json::Value::String(data.to_string()),
        );
    }
    if let Some(path) = path {
        sentinel.insert(
            "path".to_string(),
            serde_json::Value::String(path.to_string()),
        );
    }
    serde_json::Value::Object(sentinel).to_string()
}

async fn run_image_generate_and_count_statuses(data_url: Option<&str>) -> (bool, usize) {
    let (channels, statuses) = new_stubbed_channels("test-chan").await;
    let agent = build_agent_with_stub_channel(channels);
    let session = Arc::new(Mutex::new(Session::new("test-user")));
    let message = IncomingMessage::new("test-chan", "test-user", "generate an image");
    let delegate = make_delegate(&agent, session, &message);
    let output = sentinel_json(data_url, Some("/tmp/image.png"));
    let result = delegate
        .maybe_emit_image_sentinel("image_generate", &output)
        .await;
    let count = statuses.lock().expect_valid("statuses lock poisoned").len();
    (result, count)
}

struct ImageSentinelHarness {
    agent: Agent,
    session: Arc<Mutex<Session>>,
    message: IncomingMessage,
    statuses: Arc<std::sync::Mutex<Vec<StatusUpdate>>>,
}

impl ImageSentinelHarness {
    fn delegate(&self) -> super::super::delegate::ChatDelegate<'_> {
        make_delegate(&self.agent, Arc::clone(&self.session), &self.message)
    }
}

#[fixture]
async fn image_sentinel_harness() -> ImageSentinelHarness {
    let (channels, statuses) = new_stubbed_channels("test-chan").await;
    let agent = build_agent_with_stub_channel(channels);
    let session = Arc::new(Mutex::new(Session::new("test-user")));
    let message = IncomingMessage::new("test-chan", "test-user", "generate an image");

    ImageSentinelHarness {
        agent,
        session,
        message,
        statuses,
    }
}

#[rstest]
#[case("image_generate")]
#[case("image_edit")]
#[tokio::test]
async fn delegate_emits_image_generated_for_valid_data_url(
    #[case] tool_name: &str,
    #[future] image_sentinel_harness: ImageSentinelHarness,
) {
    let harness = image_sentinel_harness.await;
    let delegate = harness.delegate();

    let output = sentinel_json(Some("data:image/png;base64,abc123"), Some("/tmp/image.png"));

    let result = delegate.maybe_emit_image_sentinel(tool_name, &output).await;

    assert!(
        result,
        "should return true for {tool_name} with valid sentinel"
    );

    let captured = harness
        .statuses
        .lock()
        .expect_valid("statuses lock poisoned");
    assert_eq!(captured.len(), 1, "should have emitted exactly one status");
    match &captured[0] {
        StatusUpdate::ImageGenerated { data_url, path } => {
            assert_eq!(data_url, "data:image/png;base64,abc123");
            assert_eq!(path.as_deref(), Some("/tmp/image.png"));
        }
        other => panic!("Expected ImageGenerated, got {:?}", other),
    }
}

#[rstest]
#[case(None, "should NOT emit any status when data URL is empty")]
#[case(
    Some("https://example.test/image.png"),
    "should NOT emit any status when data URL is not a data URL"
)]
#[tokio::test]
async fn delegate_skips_broadcast_for_invalid_data_urls(
    #[case] data_url: Option<&str>,
    #[case] expected_message: &str,
) {
    let (result, count) = run_image_generate_and_count_statuses(data_url).await;

    assert!(
        result,
        "should return true (sentinel detected) even when data is invalid"
    );
    assert_eq!(count, 0, "{expected_message}");
}

#[rstest]
#[tokio::test]
async fn delegate_returns_false_for_non_image_tool(
    #[future] image_sentinel_harness: ImageSentinelHarness,
) {
    let harness = image_sentinel_harness.await;
    let delegate = harness.delegate();

    let output = sentinel_json(Some("data:image/png;base64,abc123"), None);

    let result = delegate.maybe_emit_image_sentinel("echo", &output).await;

    assert!(!result, "should return false for non-image tool");

    let captured = harness
        .statuses
        .lock()
        .expect_valid("statuses lock poisoned");
    assert!(
        captured.is_empty(),
        "should NOT emit any status for non-image tool"
    );
}
