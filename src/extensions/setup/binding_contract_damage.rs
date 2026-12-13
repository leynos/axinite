//! Damage scenarios for the shared endpoint-binding contract.
//!
//! Split from `binding_contract` so each module stays within the repository's
//! size budget. The scenarios are unchanged; only their location moved.

use std::sync::Arc;

use super::binding::EndpointBindingRepository;
use super::binding_test_support::{configure, endpoint, state, status_of, test_crypto_with, url};
use super::model::EndpointKind;
use super::service::{EndpointBindingService, EndpointState};

use super::binding_contract::{DamageInputs, SENTINEL, endpoint_identity, tamper};

/// Corruption, a wrong key, and a changed kind are reported, not hidden.
pub(super) async fn scenario_reports_damage<F>(
    repository: &Arc<dyn EndpointBindingRepository>,
    inputs: &DamageInputs<'_, F>,
) where
    F: Fn() -> Arc<dyn EndpointBindingRepository>,
{
    scenario_corrupt_ciphertext(repository, inputs).await;
    scenario_wrong_key(inputs).await;
    scenario_changed_kind(repository, inputs).await;
}

/// A flipped ciphertext byte reads back as corrupt, never as absent.
async fn scenario_corrupt_ciphertext<F>(
    repository: &Arc<dyn EndpointBindingRepository>,
    inputs: &DamageInputs<'_, F>,
) where
    F: Fn() -> Arc<dyn EndpointBindingRepository>,
{
    let reloaded = inputs.reloaded;
    let owner = inputs.owner;
    configure(reloaded, owner, "calendar", SENTINEL).await;
    tamper(repository, owner, "calendar", |record| {
        let last = record.encrypted_value.last_mut().expect("non-empty");
        *last ^= 0x01;
    })
    .await;
    assert_eq!(
        status_of(reloaded, owner, "calendar").await,
        EndpointState::Corrupt
    );
    assert!(reloaded.clear(owner, inputs.calendar).await.expect("clear"));
}

/// A different master key cannot authenticate the stored row.
async fn scenario_wrong_key<F>(inputs: &DamageInputs<'_, F>)
where
    F: Fn() -> Arc<dyn EndpointBindingRepository>,
{
    // The row must exist for this to be a wrong-key case rather than an
    // absent one; the preceding scenario clears what it wrote.
    configure(inputs.reloaded, inputs.owner, "calendar", SENTINEL).await;
    let wrong_key = EndpointBindingService::new(
        (inputs.make_repository)(),
        test_crypto_with(&"b".repeat(32)),
    );
    assert_eq!(
        status_of(&wrong_key, inputs.owner, "calendar").await,
        EndpointState::Corrupt
    );
    assert!(
        inputs
            .reloaded
            .clear(inputs.owner, inputs.calendar)
            .await
            .expect("clear")
    );
}

/// A changed manifest kind is stale until replaced, and a replacement of the
/// new kind is then configured.
async fn scenario_changed_kind<F>(
    repository: &Arc<dyn EndpointBindingRepository>,
    inputs: &DamageInputs<'_, F>,
) where
    F: Fn() -> Arc<dyn EndpointBindingRepository>,
{
    let reloaded = inputs.reloaded;
    let owner = inputs.owner;
    configure(reloaded, owner, "calendar", SENTINEL).await;
    tamper(repository, owner, "calendar", |record| {
        record.endpoint_kind = EndpointKind::parse("caldav").expect("valid kind");
    })
    .await;
    let stale = status_of(reloaded, owner, "calendar").await;
    assert_eq!(
        stale,
        EndpointState::Stale,
        "a changed kind is stale, not corrupt"
    );
    assert!(stale.needs_attention());
    assert!(!stale.is_configured());

    assert!(reloaded.clear(owner, inputs.calendar).await.expect("clear"));
    let upgraded = vec![endpoint("calendar", "caldav", false)];
    let identity = endpoint_identity(&upgraded[0]);
    reloaded
        .replace(owner, &identity, &url(SENTINEL))
        .await
        .expect("replace after kind change");
    let statuses = reloaded.statuses(owner, &upgraded).await.expect("status");
    assert_eq!(state(&statuses, "calendar"), EndpointState::Configured);
    assert!(reloaded.clear(owner, inputs.calendar).await.expect("clear"));
}
