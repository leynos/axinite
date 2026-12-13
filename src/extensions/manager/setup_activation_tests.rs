//! Activation success and failure branches after a setup submission.
//!
//! The no-op ports in the shared fixture always fail, so these tests inject
//! explicit success and failure stubs and assert the returned activation
//! result, message, and stored activation error.

use std::sync::Arc;

use super::setup_fixture::{
    ActivationPorts, CHANNEL_MANIFEST, TOOL_MANIFEST, build_fixture_with_ports, endpoint_op,
    secret_op,
};
use crate::extensions::activation::{
    ActivationFuture, WasmChannelActivationPort, WasmToolActivationPort,
};
use crate::extensions::setup::{
    PlannedEffect, ProviderValidationError, ProviderValidationFuture, SetupProviderValidator,
};
use crate::extensions::{ActivateResult, CompletedOutcome, ExtensionError, ExtensionKind};

struct ToolActivation {
    succeed: bool,
}

impl WasmToolActivationPort for ToolActivation {
    fn activate_wasm_tool<'a>(&'a self, name: &'a str) -> ActivationFuture<'a> {
        let succeed = self.succeed;
        Box::pin(async move {
            if succeed {
                Ok(ActivateResult {
                    name: name.to_string(),
                    kind: ExtensionKind::WasmTool,
                    tools_loaded: vec![name.to_string()],
                    message: "Tool ready.".to_string(),
                })
            } else {
                Err(ExtensionError::ActivationFailed("boom".to_string()))
            }
        })
    }
}

struct ChannelActivation {
    succeed: bool,
}

impl WasmChannelActivationPort for ChannelActivation {
    fn activate_wasm_channel<'a>(&'a self, name: &'a str) -> ActivationFuture<'a> {
        let succeed = self.succeed;
        Box::pin(async move {
            if succeed {
                Ok(ActivateResult {
                    name: name.to_string(),
                    kind: ExtensionKind::WasmChannel,
                    tools_loaded: Vec::new(),
                    message: "Channel ready.".to_string(),
                })
            } else {
                Err(ExtensionError::ActivationFailed("boom".to_string()))
            }
        })
    }

    fn activate_channel_relay<'a>(&'a self, name: &'a str) -> ActivationFuture<'a> {
        self.activate_wasm_channel(name)
    }
}

fn tool_fixture(succeed: bool) -> super::setup_fixture::Fixture {
    build_fixture_with_ports(
        "jmap",
        TOOL_MANIFEST,
        None,
        ActivationPorts {
            tool: Arc::new(ToolActivation { succeed }),
            channel: Arc::new(ChannelActivation { succeed }),
            provider: Arc::new(crate::extensions::setup::NoopProviderValidator),
        },
    )
}

fn channel_fixture(succeed: bool) -> super::setup_fixture::Fixture {
    let fixture = build_fixture_with_ports(
        "demo-channel",
        CHANNEL_MANIFEST,
        None,
        ActivationPorts {
            tool: Arc::new(ToolActivation { succeed }),
            channel: Arc::new(ChannelActivation { succeed }),
            provider: Arc::new(crate::extensions::setup::NoopProviderValidator),
        },
    );
    // The fixture writes both installed markers; remove the tool marker so
    // the extension is identified as a channel.
    ambient_fs::remove_file(fixture._dir.path().join("tools").join("demo-channel.wasm"))
        .expect("remove the tool marker");
    fixture
}

#[tokio::test]
async fn a_ready_tool_activates_through_its_port() {
    let fixture = tool_fixture(true);

    let application = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("calendar", "https://mail.example.com/caldav"),
                endpoint_op("contacts", "https://mail.example.com/carddav"),
            ],
        )
        .await
        .expect("submission");

    assert!(application.activated());
    assert!(matches!(
        application.completed_outcome(),
        Some(CompletedOutcome::ToolActivated { detail }) if detail == "Tool ready."
    ));
}

#[tokio::test]
async fn a_failed_tool_activation_is_reported_without_claiming_success() {
    let fixture = tool_fixture(false);

    let application = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("calendar", "https://mail.example.com/caldav"),
                endpoint_op("contacts", "https://mail.example.com/carddav"),
            ],
        )
        .await
        .expect("submission");

    assert!(!application.activated());
    assert!(matches!(
        application.completed_outcome(),
        Some(CompletedOutcome::ToolActivationFailed)
    ));
    assert!(application.snapshot().ready());
}

#[tokio::test]
async fn a_channel_activation_success_clears_the_stored_error() {
    let fixture = channel_fixture(true);
    fixture
        .manager
        .activation_errors
        .write()
        .await
        .insert("demo-channel".to_string(), "old error".to_string());

    let application = fixture
        .manager
        .apply_setup("demo-channel", vec![secret_op("api_key", "key")])
        .await
        .expect("submission");

    assert!(application.activated());
    assert!(
        !fixture
            .manager
            .activation_errors
            .read()
            .await
            .contains_key("demo-channel")
    );
}

#[tokio::test]
async fn a_channel_activation_failure_stores_the_error() {
    let fixture = channel_fixture(false);

    let application = fixture
        .manager
        .apply_setup("demo-channel", vec![secret_op("api_key", "key")])
        .await
        .expect("submission");

    assert!(!application.activated());
    assert!(
        fixture
            .manager
            .activation_errors
            .read()
            .await
            .contains_key("demo-channel")
    );
}

/// A written credential on an OAuth tool forwards the authorization URL.
#[tokio::test]
async fn a_credential_write_on_an_oauth_tool_forwards_the_authorization_url() {
    const OAUTH_MANIFEST: &str = r#"{
      "auth": {
        "secret_name": "google_oauth_token",
        "display_name": "Google",
        "oauth": {
          "authorization_url": "https://accounts.example.com/o/oauth2/auth",
          "token_url": "https://accounts.example.com/token",
          "scopes": ["scope"]
        }
      },
      "setup": {
        "fields": [
          {"type": "secret", "name": "token", "prompt": "API token"}
        ]
      }
    }"#;
    let fixture = build_fixture_with_ports(
        "jmap",
        OAUTH_MANIFEST,
        None,
        ActivationPorts {
            tool: Arc::new(ToolActivation { succeed: true }),
            channel: Arc::new(ChannelActivation { succeed: true }),
            provider: Arc::new(crate::extensions::setup::NoopProviderValidator),
        },
    );

    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("submission");

    assert!(application.activated());
    assert!(
        application.auth_url().is_some(),
        "the authorization URL is forwarded after a credential write"
    );
}

struct RejectingProvider;

impl SetupProviderValidator for RejectingProvider {
    fn validate<'a>(
        &'a self,
        _extension: &'a str,
        _effects: &'a [PlannedEffect],
    ) -> ProviderValidationFuture<'a> {
        Box::pin(async {
            Err(ProviderValidationError::Rejected {
                category: crate::extensions::setup::TOKEN_REJECTED_CATEGORY,
                field: "telegram_bot_token".to_string(),
            })
        })
    }
}

/// A provider rejection stops the submission before any write.
#[tokio::test]
async fn a_rejected_provider_credential_writes_nothing() {
    let fixture = build_fixture_with_ports(
        "jmap",
        TOOL_MANIFEST,
        None,
        ActivationPorts {
            tool: Arc::new(ToolActivation { succeed: true }),
            channel: Arc::new(ChannelActivation { succeed: true }),
            provider: Arc::new(RejectingProvider),
        },
    );

    let error = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect_err("the provider rejection is reported");
    assert!(matches!(
        error,
        ExtensionError::SetupRejected { category, .. }
            if category == crate::extensions::setup::TOKEN_REJECTED_CATEGORY
    ));
    assert!(
        !fixture
            .secrets
            .exists("test", "token")
            .await
            .expect("store readable"),
        "no credential is written after a provider rejection"
    );
}
