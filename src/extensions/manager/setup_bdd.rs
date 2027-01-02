//! Behaviour scenarios for typed setup and confidential endpoint bindings.
//!
//! The feature file lives at the plan's path, `tests/features/endpoint_setup.feature`.
//! Steps drive the real manager over the synthetic manifest fixture, so the
//! planner, executor, stores, and readiness rules run together.

use rstest::fixture;
use rstest_bdd_macros::{given, scenario, then, when};

use crate::extensions::setup::{EndpointName, EndpointState};
use crate::extensions::{CompletedOutcome, FieldOutcome};

use super::setup_fixture::{Fixture, TOOL_MANIFEST, endpoint_op, fixture, secret_op};

const OPTIONAL_ENDPOINT_URL: &str = "https://mail.example.com/carddav";

#[derive(Default)]
struct SetupWorld {
    fixture: Option<Fixture>,
    application: Option<crate::extensions::SetupApplication>,
    rejection: Option<crate::extensions::ExtensionError>,
    snapshot_ready: Option<bool>,
}

#[fixture]
fn setup_world() -> SetupWorld {
    SetupWorld::default()
}

impl SetupWorld {
    fn fixture(&self) -> &Fixture {
        self.fixture.as_ref().expect("Given step installs the tool")
    }
}

#[given("an installed tool that declares one credential and two endpoints")]
fn installed_tool(setup_world: &mut SetupWorld) {
    assert!(TOOL_MANIFEST.contains("\"name\": \"calendar\""));
    setup_world.fixture = Some(fixture());
}

#[given("the endpoint store refuses every write")]
fn endpoint_store_refuses_writes(setup_world: &mut SetupWorld) {
    setup_world.fixture().repository.fail_writes();
}

#[given("the endpoint store commits but loses the acknowledgement")]
fn endpoint_store_loses_acknowledgement(setup_world: &mut SetupWorld) {
    setup_world
        .fixture()
        .repository
        .lose_write_acknowledgements();
}

#[when("the user submits the credential and the required endpoint")]
fn submits_mixed(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    let application = block_on(fixture.manager.apply_setup(
        "jmap",
        vec![
            endpoint_op("calendar", "https://mail.example.com/caldav"),
            secret_op("token", "s3cret"),
        ],
    ))
    .expect("submission applies");
    setup_world.snapshot_ready = Some(application.snapshot().ready());
    setup_world.application = Some(application);
}

#[when("the user submits the required endpoint")]
fn submits_required_endpoint(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    let application = block_on(fixture.manager.apply_setup(
        "jmap",
        vec![endpoint_op("calendar", "https://mail.example.com/caldav")],
    ))
    .expect("submission applies");
    setup_world.snapshot_ready = Some(application.snapshot().ready());
    setup_world.application = Some(application);
}

#[when("the user submits the credential and then the required endpoint")]
fn submits_credential_then_endpoint(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    let application = block_on(fixture.manager.apply_setup(
        "jmap",
        vec![
            secret_op("token", "s3cret"),
            endpoint_op("calendar", "https://mail.example.com/caldav"),
        ],
    ))
    .expect("submission applies");
    setup_world.snapshot_ready = Some(application.snapshot().ready());
    setup_world.application = Some(application);
}

#[when("the user submits only the credential")]
fn submits_credential_only(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    let application = block_on(
        fixture
            .manager
            .apply_setup("jmap", vec![secret_op("token", "s3cret")]),
    )
    .expect("submission applies");
    setup_world.snapshot_ready = Some(application.snapshot().ready());
    setup_world.application = Some(application);
}

#[when("the user submits an endpoint that is not HTTPS")]
fn submits_insecure_endpoint(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    setup_world.rejection = Some(
        block_on(fixture.manager.apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("calendar", "http://insecure.example.com/"),
            ],
        ))
        .expect_err("insecure endpoint is rejected"),
    );
}

#[when("the user stores the credential and both endpoints")]
fn stores_both_endpoints(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    block_on(fixture.manager.apply_setup(
        "jmap",
        vec![
            secret_op("token", "s3cret"),
            endpoint_op("calendar", "https://mail.example.com/caldav"),
            endpoint_op("contacts", OPTIONAL_ENDPOINT_URL),
        ],
    ))
    .expect("submission applies");
}

#[when("the optional endpoint's stored record is damaged")]
fn damages_optional_endpoint(setup_world: &mut SetupWorld) {
    let fixture = setup_world.fixture();
    let before = block_on(fixture.manager.setup_snapshot("jmap")).expect("snapshot");
    assert!(
        before.ready(),
        "readiness must hold before the optional record is damaged"
    );
    let scope = crate::extensions::setup::BindingScope::new("test", "jmap");
    block_on(fixture.repository.mutate_row(&scope, "contacts", |record| {
        record.encrypted_value[0] ^= 0xff;
    }));
    let snapshot = block_on(fixture.manager.setup_snapshot("jmap")).expect("snapshot");
    setup_world.snapshot_ready = Some(snapshot.ready());
    setup_world.application = None;
}

#[then("each submitted field reports a stored outcome")]
fn each_field_stored(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    assert_eq!(application.outcomes().len(), 2);
    assert!(
        application
            .outcomes()
            .iter()
            .all(|report| report.outcome() == FieldOutcome::Stored)
    );
}

#[then("the setup snapshot reports readiness")]
fn snapshot_ready(setup_world: &SetupWorld) {
    assert_eq!(setup_world.snapshot_ready, Some(true));
}

#[then("the optional endpoint may remain missing")]
fn optional_endpoint_missing(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    assert_eq!(
        application
            .snapshot()
            .endpoint_state(&EndpointName::parse("contacts").expect("valid")),
        Some(EndpointState::Missing)
    );
}

#[then("the snapshot reports the required endpoint as missing")]
fn required_endpoint_missing(setup_world: &SetupWorld) {
    assert_eq!(setup_world.snapshot_ready, Some(false));
    let application = setup_world.application.as_ref().expect("submission ran");
    assert!(matches!(
        application.completed_outcome(),
        Some(CompletedOutcome::Incomplete)
    ));
}

#[then("the extension is not activated")]
fn not_activated(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    assert!(!application.activated());
}

/// The outcome recorded for one declared field.
fn outcome_of(
    application: &crate::extensions::SetupApplication,
    field: &crate::extensions::setup::FieldKey,
) -> FieldOutcome {
    application
        .outcomes()
        .iter()
        .find(|report| report.field() == field)
        .map(|report| report.outcome())
        .expect("field has an outcome")
}

#[then("the endpoint outcome is indeterminate")]
fn endpoint_indeterminate(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    let field = crate::extensions::setup::FieldKey::Endpoint(
        EndpointName::parse("calendar").expect("valid"),
    );
    assert_eq!(outcome_of(application, &field), FieldOutcome::Indeterminate);
}

#[then("the later credential effect is skipped")]
fn credential_skipped(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    let field = crate::extensions::setup::FieldKey::Secret(
        crate::extensions::setup::CredentialName::parse("token").expect("valid"),
    );
    assert_eq!(outcome_of(application, &field), FieldOutcome::Skipped);
}

#[then("the endpoint is stored but reported indeterminate")]
fn endpoint_stored_indeterminate(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    let field = crate::extensions::setup::FieldKey::Endpoint(
        EndpointName::parse("calendar").expect("valid"),
    );
    assert_eq!(outcome_of(application, &field), FieldOutcome::Indeterminate);
    let stored = block_on(setup_world.fixture().repository.stored());
    assert!(
        stored
            .iter()
            .any(|(_, record)| record.endpoint_name.as_str() == "calendar"),
        "the store committed the row even though the acknowledgement was lost"
    );
}

#[then("the credential outcome is stored")]
fn credential_stored(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    let field = crate::extensions::setup::FieldKey::Secret(
        crate::extensions::setup::CredentialName::parse("token").expect("valid"),
    );
    assert_eq!(outcome_of(application, &field), FieldOutcome::Stored);
}

#[then("the submission does not report success")]
fn not_successful(setup_world: &SetupWorld) {
    let application = setup_world.application.as_ref().expect("submission ran");
    assert!(!application.succeeded());
}

#[then("the submission is rejected with the insecure-scheme category")]
fn rejected_insecure(setup_world: &SetupWorld) {
    match setup_world.rejection.as_ref().expect("rejection captured") {
        crate::extensions::ExtensionError::SetupRejected { category, .. } => {
            assert_eq!(*category, "endpoint_insecure_scheme");
        }
        other => panic!("expected a setup rejection, got {other:?}"),
    }
}

#[then("the credential store holds no value")]
fn no_credential_stored(setup_world: &SetupWorld) {
    let exists = block_on(setup_world.fixture().secrets.exists("test", "token"))
        .expect("credential store readable");
    assert!(!exists);
}

#[then("the optional endpoint reports a corrupt state")]
fn optional_endpoint_corrupt(setup_world: &SetupWorld) {
    let fixture = setup_world.fixture();
    let snapshot = block_on(fixture.manager.setup_snapshot("jmap")).expect("snapshot");
    assert_eq!(
        snapshot.endpoint_state(&EndpointName::parse("contacts").expect("valid")),
        Some(EndpointState::Corrupt)
    );
}

#[then("the setup snapshot is not ready")]
fn snapshot_not_ready(setup_world: &SetupWorld) {
    assert_eq!(setup_world.snapshot_ready, Some(false));
}

/// Run one future to completion on a current-thread runtime.
///
/// The BDD steps are synchronous; the repository deliberately does not pull a
/// runtime into its own API, so the step owns a small one.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A mixed submission stores each field and reports readiness"
)]
fn a_mixed_submission_stores_each_field(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A missing required endpoint keeps the extension unready"
)]
fn a_missing_required_endpoint_keeps_the_extension_unready(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A refused write reports a partial result"
)]
fn a_refused_write_reports_a_partial_result(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A committed write with a lost acknowledgement is indeterminate"
)]
fn a_committed_write_with_a_lost_acknowledgement_is_indeterminate(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A committed field remains when a later write is unacknowledged"
)]
fn a_committed_field_remains_when_a_later_write_is_unacknowledged(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "A rejected submission writes nothing"
)]
fn a_rejected_submission_writes_nothing(setup_world: SetupWorld) {
    let _ = setup_world;
}

#[scenario(
    path = "tests/features/endpoint_setup.feature",
    name = "An optional corrupt endpoint blocks readiness"
)]
fn an_optional_corrupt_endpoint_blocks_readiness(setup_world: SetupWorld) {
    let _ = setup_world;
}
