"""Contracts for the libSQL coverage report hand-off and roll-up.

The publisher saves its LCOV report for the separate Codecov job. These
contracts keep the artefact, OIDC upload and successful-job roll-up connected.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import typing as typ

from _workflow_files import load
from _workflow_policy import SHA_RE, WORKFLOW_DIR

WORKFLOW: typ.Final[str] = "coverage.yml"
ARTEFACT_NAME: typ.Final[str] = "libsql-only-lcov"
PUBLISHER_JOB: typ.Final[str] = "coverage-libsql"
CODECOV_JOB: typ.Final[str] = "codecov-libsql"
GATE_JOB: typ.Final[str] = "coverage-gate"

#: Action repositories, without their refs. Dependabot owns the version, so
#: these contracts assert which action runs and how it is invoked rather than
#: the release a bump selected (see the developers' guide, "Workflow pins and
#: Dependabot"). Pinning is asserted as a shape, and agreement between the two
#: halves of the hand-off is asserted across the invocations.
CHECKOUT_ACTION: typ.Final[str] = "actions/checkout@"
UPLOAD_ARTEFACT_ACTION: typ.Final[str] = "actions/upload-artifact@"
DOWNLOAD_ARTEFACT_ACTION: typ.Final[str] = "actions/download-artifact@"
CODECOV_ACTION: typ.Final[str] = "codecov/codecov-action@"
GATED_JOBS: typ.Final[frozenset[str]] = frozenset(
    {"coverage", PUBLISHER_JOB, CODECOV_JOB, "e2e-coverage", "compile-contracts"}
)

#: The publisher step that produces the report the hand-off carries, and the
#: step that saves it. Naming both lets the contract hold their order as well
#: as their inputs.
GENERATE_STEP: typ.Final[str] = "Generate coverage and the ratchet baseline"
SAVE_STEP: typ.Final[str] = "Save the libsql-only report for the Codecov upload"

#: The Codecov job's two halves of the same hand-off.
FETCH_STEP: typ.Final[str] = "Fetch the libsql-only report"
UPLOAD_STEP: typ.Final[str] = "Upload to Codecov"


def _job(name: str) -> dict[str, object]:
    """Return one required job from the coverage workflow."""
    jobs = load(WORKFLOW_DIR / WORKFLOW).get("jobs")
    assert isinstance(jobs, dict), f"{WORKFLOW} must declare a jobs mapping"
    job = jobs.get(name)
    assert isinstance(job, dict), f"{WORKFLOW} must declare a {name!r} job"
    return job


def _steps(job: dict[str, object]) -> list[dict[str, object]]:
    """Return a job's step mappings."""
    steps = job.get("steps")
    assert isinstance(steps, list), "the job must declare steps"
    return [step for step in steps if isinstance(step, dict)]


def _step(job: dict[str, object], name: str) -> dict[str, object]:
    """Return a named workflow step, failing loudly if it was renamed."""
    for step in _steps(job):
        if step.get("name") == name:
            return step
    message = f"the job must declare the {name!r} step"
    raise AssertionError(message)


def _step_index(job: dict[str, object], name: str) -> int:
    """Return the position of a named step, failing loudly if it was renamed.

    `_step` proves a step exists, not when it runs. A hand-off whose steps are
    present but reordered still satisfies every input check, so the ordering
    contracts below need the index as well as the mapping.
    """
    for index, step in enumerate(_steps(job)):
        if step.get("name") == name:
            return index
    message = f"the job must declare the {name!r} step"
    raise AssertionError(message)


def _with(step: dict[str, object]) -> dict[str, object]:
    """Return a step's `with` mapping."""
    inputs = step.get("with")
    assert isinstance(inputs, dict), f"{step.get('name')!r} must declare inputs"
    return inputs


def _needs(job: dict[str, object]) -> set[str]:
    """Return a job's declared prerequisites."""
    needs = job.get("needs")
    assert isinstance(needs, list), "the job must declare a needs list"
    return {str(job_name) for job_name in needs}


def _uses(step: dict[str, object]) -> str:
    """Return the action a step invokes."""
    uses = step.get("uses")
    assert isinstance(uses, str), f"{step.get('name')!r} must use an action"
    return uses


def _action_ref(step: dict[str, object]) -> str:
    """Return the ref of the action a step invokes."""
    return _uses(step).split("@", 1)[1]


def _checkout(job: dict[str, object]) -> dict[str, object]:
    """Return a job's checkout step."""
    for step in _steps(job):
        if str(step.get("uses", "")).startswith(CHECKOUT_ACTION):
            return step
    message = "the job must declare a checkout step"
    raise AssertionError(message)


def _assert_action(
    step: dict[str, object], action: str, *, pinned: bool, purpose: str
) -> None:
    """Assert a step invokes `action`, keeping any SHA pin intact.

    The release behind the ref is Dependabot's to change. The action's identity
    and, where the workflow pins it, a full-commit ref are the invocation's
    contract: a bump moves the SHA without failing the test, while a switch to
    another action or a mutable branch still does.
    """
    uses = _uses(step)
    assert uses.startswith(action), f"{purpose} must use {action}, got {uses!r}"
    if pinned:
        ref = _action_ref(step)
        assert SHA_RE.fullmatch(ref), (
            f"{purpose} must pin {action.rstrip('@')} to a full commit SHA, "
            f"got {ref!r}"
        )


def test_libsql_publisher_saves_a_short_lived_lcov_artefact() -> None:
    """Fail the publisher if it cannot hand off its report to Codecov."""
    publisher = _job(PUBLISHER_JOB)
    checkout = _checkout(publisher)
    _assert_action(
        checkout,
        CHECKOUT_ACTION,
        pinned=True,
        purpose="the publisher's checkout",
    )
    assert _with(checkout).get("persist-credentials") is False, (
        "the publisher checkout must not persist Git credentials"
    )
    upload = _step(publisher, SAVE_STEP)
    assert _step_index(publisher, GENERATE_STEP) < _step_index(publisher, SAVE_STEP), (
        "the publisher must generate the report before saving it for Codecov; "
        "saved first, the artefact would carry a report that does not exist yet"
    )

    _assert_action(
        upload,
        UPLOAD_ARTEFACT_ACTION,
        pinned=False,
        purpose="the publisher's artefact upload",
    )
    inputs = _with(upload)
    assert inputs.get("name") == ARTEFACT_NAME, (
        "the publisher and Codecov job must share the same artefact name"
    )
    assert inputs.get("path") == "lcov.info", (
        "the publisher must save the LCOV report used by Codecov"
    )
    assert inputs.get("if-no-files-found") == "error", (
        "the publisher must fail when its LCOV report is missing"
    )
    assert inputs.get("retention-days") == 1, (
        "the libSQL report artefact must be retained for one day"
    )


def test_codecov_job_downloads_and_uploads_the_publisher_artefact() -> None:
    """Keep the OIDC job tied to the report produced by the publisher."""
    job = _job(CODECOV_JOB)
    assert _needs(job) == {PUBLISHER_JOB}, (
        "the Codecov job must wait for the libSQL publisher"
    )

    permissions = job.get("permissions")
    assert isinstance(permissions, dict), "the Codecov job must declare permissions"
    assert permissions == {"contents": "read", "id-token": "write"}, (
        "the Codecov job must have read-only contents and OIDC permissions"
    )

    download = _step(job, FETCH_STEP)
    assert _step_index(job, FETCH_STEP) < _step_index(job, UPLOAD_STEP), (
        "the Codecov job must download the report before uploading it; uploaded "
        "first, there is no downloaded report to send"
    )
    _assert_action(
        download,
        DOWNLOAD_ARTEFACT_ACTION,
        pinned=True,
        purpose="the Codecov job's artefact download",
    )
    assert _with(download).get("name") == ARTEFACT_NAME, (
        "the Codecov job must download the publisher's LCOV artefact"
    )

    upload = _step(job, UPLOAD_STEP)
    _assert_action(
        upload,
        CODECOV_ACTION,
        pinned=True,
        purpose="the Codecov job's upload",
    )
    inputs = _with(upload)
    assert inputs.get("files") == "lcov.info", (
        "Codecov must upload the report downloaded from the publisher"
    )
    assert inputs.get("flags") == "libsql-only", (
        "the Codecov report must use the libsql-only flag"
    )
    assert inputs.get("disable_search") is True, (
        "the Codecov job must upload only the explicit LCOV report"
    )
    assert inputs.get("use_oidc") is True, "the Codecov job must authenticate with OIDC"
    assert inputs.get("fail_ci_if_error") is True, (
        "the Codecov job must fail if report upload fails"
    )

    checkout = _steps(job)[0]
    _assert_action(
        checkout,
        CHECKOUT_ACTION,
        pinned=True,
        purpose="the Codecov job's checkout",
    )


def test_the_hand_off_jobs_check_out_the_same_revision() -> None:
    """Both ends of the report hand-off must agree on their checkout ref.

    The value is Dependabot's. Comparing the invocations keeps the suite green
    across a bump while still failing a partial one, which would run the
    publisher and the uploader on different revisions of the same workflow.
    """
    publisher_ref = _action_ref(_checkout(_job(PUBLISHER_JOB)))
    codecov_ref = _action_ref(_checkout(_job(CODECOV_JOB)))
    assert publisher_ref == codecov_ref, (
        "the publisher and Codecov jobs must check out the same revision; "
        f"found {publisher_ref!r} and {codecov_ref!r}"
    )


def test_coverage_gate_checks_every_required_job_result() -> None:
    """The successful roll-up must depend on and check all coverage jobs."""
    gate = _job(GATE_JOB)
    assert "if" not in gate, "the shared CV-005 contract forbids a job condition"
    assert _needs(gate) == GATED_JOBS, (
        "the coverage gate must depend on every coverage and compile-contract job"
    )
    run_steps = [step for step in _steps(gate) if isinstance(step.get("run"), str)]
    assert len(run_steps) == 1, "the coverage gate must have one result-check step"
    script = str(run_steps[0]["run"])

    for job_name in GATED_JOBS:
        assert f"needs.{job_name}.result" in script, (
            f"the coverage gate must fail when {job_name} does not succeed"
        )
    assert '!= "success"' in script, (
        "the coverage gate must fail when any required job does not succeed"
    )
