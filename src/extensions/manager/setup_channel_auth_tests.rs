//! Channel auth-status branch coverage and read-only listing checks.
//!
//! Split from `setup_token_readiness_tests` so each module stays inside the
//! repository's module-length budget.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{
    CHANNEL_MANIFEST, TOOL_MANIFEST, build_fixture, build_fixture_with, channel_fixture,
    endpoint_op, fixture_with_store, secret_op,
};
use super::setup_readiness_tests::HUGE_AUTO_SECRET_MANIFEST;
use crate::extensions::manager::setup_state::{AuthRequirement, SetupSnapshot};
use crate::extensions::{ExtensionKind, ToolAuthState};

/// A channel manifest with one required endpoint and no credentials.
const ENDPOINT_ONLY_CHANNEL_MANIFEST: &str = r#"{
  "name": "demo-channel",
  "setup": {
    "fields": [
      {"type": "endpoint", "name": "calendar", "kind": "caldav", "prompt": "Calendar URL"}
    ]
  }
}"#;

#[tokio::test]
async fn channel_auth_status_covers_every_branch() {
    // A store read failure is an error, not a state.
    let failing = build_fixture_with(
        "demo-channel",
        HUGE_AUTO_SECRET_MANIFEST,
        Some(Arc::new(FailingSecretsStore::new())),
    );
    assert!(
        failing
            .manager
            .check_channel_auth_status("demo-channel")
            .await
            .is_err(),
        "an unreadable snapshot is an error"
    );

    // A missing required secret needs setup.
    let missing = channel_fixture();
    assert_eq!(
        missing
            .manager
            .check_channel_auth_status("demo-channel")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsSetup
    );

    // A stored secret is ready.
    missing
        .manager
        .apply_setup("demo-channel", vec![secret_op("api_key", "key")])
        .await
        .expect("submission applies");
    assert_eq!(
        missing
            .manager
            .check_channel_auth_status("demo-channel")
            .await
            .expect("auth status"),
        ToolAuthState::Ready
    );

    // A missing required endpoint is unready even with no credentials.
    let endpoint_only = build_fixture("demo-channel", ENDPOINT_ONLY_CHANNEL_MANIFEST);
    assert_eq!(
        endpoint_only
            .manager
            .check_channel_auth_status("demo-channel")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsSetup
    );
    // No declared secrets is NoAuth once the declared endpoint is configured.
    endpoint_only
        .manager
        .apply_setup(
            "demo-channel",
            vec![endpoint_op("calendar", "https://mail.example.com/caldav")],
        )
        .await
        .expect("submission applies");
    assert_eq!(
        endpoint_only
            .manager
            .check_channel_auth_status("demo-channel")
            .await
            .expect("auth status"),
        ToolAuthState::NoAuth
    );
}

#[tokio::test]
async fn an_unparsable_manifest_listing_is_not_authenticated() {
    let fixture = build_fixture("jmap", "{ this is not valid json");

    let listed = fixture.manager.list(None, false).await.expect("listing");
    let entry = listed
        .iter()
        .find(|extension| extension.name == "jmap")
        .expect("jmap is listed");
    assert!(!entry.authenticated);
    assert!(
        fixture.manager.setup_readiness("jmap").await.is_err(),
        "the listing state and readiness agree that the manifest is unreadable"
    );
}

/// An unreadable auth store degrades the listing, for tools and channels.
#[tokio::test]
async fn an_unreadable_auth_store_still_lists_the_extension() {
    let tool = build_fixture_with(
        "jmap",
        TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::new())),
    );
    let listed = tool.manager.list(None, false).await.expect("listing");
    let entry = listed
        .iter()
        .find(|extension| extension.name == "jmap")
        .expect("the tool is still listed");
    assert!(!entry.authenticated);
    assert!(entry.needs_setup, "the unreadable store needs attention");

    let channel = build_fixture_with(
        "demo-channel",
        CHANNEL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::new())),
    );
    let listed = channel.manager.list(None, false).await.expect("listing");
    let entry = listed
        .iter()
        .find(|extension| extension.name == "demo-channel")
        .expect("the channel is still listed");
    assert!(!entry.authenticated);
    assert!(entry.needs_setup);
}

#[tokio::test]
async fn read_only_status_queries_do_not_write() {
    let store = Arc::new(FailingSecretsStore::failing_deletes());
    let fixture = fixture_with_store(store.clone());

    fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect("snapshot");
    fixture
        .manager
        .check_tool_auth_status("jmap")
        .await
        .expect("tool status");
    fixture
        .manager
        .check_channel_auth_status("jmap")
        .await
        .expect("channel status");

    assert_eq!(store.create_attempts(), 0, "no credential was written");
    assert_eq!(store.delete_attempts(), 0, "no credential was deleted");
}

/// Readiness follows the kind carried by the snapshot, not a second lookup.
#[tokio::test]
async fn readiness_uses_the_snapshot_kind() {
    let fixture = channel_fixture();
    let snapshot = SetupSnapshot {
        kind: ExtensionKind::WasmTool,
        declarations: Vec::new(),
        secrets: Vec::new(),
        endpoints: Vec::new(),
        auth: Some(AuthRequirement {
            secret_name: "api_token".to_string(),
            env_var: None,
            has_oauth: false,
        }),
    };

    assert!(
        !fixture
            .manager
            .setup_readiness_from("demo-channel", &snapshot)
            .await
            .expect("readiness"),
        "the tool-shaped snapshot requires a token even though the disk install is a channel"
    );
}
