//! Counter assertions for setup failure boundaries.
//!
//! These run only with the `metrics` feature. The test recorder is
//! thread-local, and `#[tokio::test]` uses a current-thread runtime, so the
//! production path emits on the thread that holds the guard.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{build_fixture_with, secret_op};
use crate::testing::metrics;

/// A tool whose only setup obligation is one required credential.
const SECRET_MANIFEST: &str = r#"{
  "setup": {
    "fields": [
      {"type": "secret", "name": "api_key", "prompt": "API key"}
    ]
  }
}"#;

/// A tool with an OAuth grant and one declared credential.
const OAUTH_TOOL_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "oauth": {
      "authorization_url": "https://example.com/authorize",
      "token_url": "https://example.com/token"
    }
  },
  "setup": {
    "fields": [
      {"type": "secret", "name": "token", "prompt": "API token"}
    ]
  }
}"#;

/// A refused credential write is counted at its failure boundary.
#[tokio::test]
async fn a_refused_write_is_counted_as_a_failed_operation() {
    let _guard = metrics::record();
    let fixture = build_fixture_with(
        "jmap",
        SECRET_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_creates())),
    );

    fixture
        .manager
        .apply_setup("jmap", vec![secret_op("api_key", "value")])
        .await
        .expect("the submission returns a reported result");

    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "write_secret"),
            ("outcome", "failed")
        ),
        1,
        "a refused credential write must be counted with its operation"
    );
    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "effect"),
            ("outcome", "indeterminate")
        ),
        1,
        "the field outcome must also be counted"
    );
}

/// A failed grant purge is counted under its own operation label.
#[tokio::test]
async fn a_failed_grant_purge_is_counted() {
    let _guard = metrics::record();
    let fixture = build_fixture_with(
        "jmap",
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_deletes())),
    );

    fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "grant_cleanup"),
            ("outcome", "failed")
        ),
        1,
        "a failed grant purge must be counted"
    );
}

/// A provider validator that cannot reach the provider.
struct UnavailableProvider;

impl crate::extensions::setup::SetupProviderValidator for UnavailableProvider {
    fn validate<'a>(
        &'a self,
        _extension: &'a str,
        _effects: &'a [crate::extensions::setup::PlannedEffect],
    ) -> crate::extensions::setup::ProviderValidationFuture<'a> {
        Box::pin(async {
            Err(
                crate::extensions::setup::ProviderValidationError::Unavailable(
                    "outage".to_string(),
                ),
            )
        })
    }
}

/// A provider outage is counted as unavailable, not as a rejection.
#[tokio::test]
async fn a_provider_outage_is_counted_as_unavailable() {
    let _guard = metrics::record();
    let fixture = super::setup_fixture::build_fixture_with_ports(
        "jmap",
        SECRET_MANIFEST,
        None,
        super::setup_fixture::ActivationPorts {
            tool: Arc::new(crate::extensions::NoOpWasmToolActivation),
            channel: Arc::new(crate::extensions::NoOpWasmChannelActivation),
            provider: Arc::new(UnavailableProvider),
        },
    );

    fixture
        .manager
        .apply_setup("jmap", vec![secret_op("api_key", "value")])
        .await
        .expect_err("a provider outage fails the submission");

    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "submission"),
            ("outcome", "unavailable")
        ),
        1,
        "a provider outage is counted as unavailable"
    );
    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "submission"),
            ("outcome", "rejected")
        ),
        0,
        "a provider outage is not a planner rejection"
    );
}

/// An invalid extension name still records a bounded submission outcome.
#[tokio::test]
async fn an_invalid_extension_name_is_counted() {
    let _guard = metrics::record();
    let fixture = build_fixture_with("jmap", SECRET_MANIFEST, None);

    fixture
        .manager
        .apply_setup("../bad", vec![secret_op("api_key", "value")])
        .await
        .expect_err("an invalid name is rejected");

    assert_eq!(
        metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "submission"),
            ("outcome", "rejected")
        ),
        1,
        "the rejected submission is still counted"
    );
}
