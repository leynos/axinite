"""Contract tests for the mutation-testing caller workflow.

The executable logic lives in the ``leynos/shared-actions`` reusable
workflow, which carries its own unit and integration tests; axinite's
caller is declarative configuration. These tests parse the caller with
PyYAML and pin the contract it must uphold, so drift (repointing the pin
at a branch, widening permissions, or losing the root-crate scoping that
keeps the vendored grammers-crypto patch crate and the out-of-workspace
tools-src/ and channels-src/ crates out of mutation) fails CI on the
pull request rather than surfacing in a scheduled or manual run. The
caller must reference the correct reusable workflow at a commit SHA;
Dependabot owns the SHA value, so these tests assert the shape of the
pin rather than the exact commit.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest
import yaml

WORKFLOW_PATH = (
    Path(__file__).resolve().parents[2]
    / ".github"
    / "workflows"
    / "mutation-testing.yml"
)

pytestmark = pytest.mark.skipif(
    not WORKFLOW_PATH.exists(),
    reason="workflow file not present in this working copy (e.g. "
    "inside a mutation-testing sandbox that does not copy .github/)",
)

#: Matches the mutation-cargo caller pinned to a full 40-hex commit SHA.
#: Dependabot owns the SHA value; this asserts the workflow path and
#: pin shape only, not which commit is pinned.
USES_RE: re.Pattern[str] = re.compile(
    r"leynos/shared-actions/\.github/workflows/mutation-cargo\.yml@[0-9a-f]{40}"
)

#: Test-support scaffolding compiled into non-test builds; mutants
#: there survive as noise. src/tools/builder/testing.rs is production
#: code and must NOT appear here.
SCAFFOLDING_EXCLUDES = (
    "src/testing/**",
    "src/testing_wasm.rs",
    "src/skills/test_support.rs",
    "src/channels/web/test_helpers.rs",
)

#: Commands the setup block must run so mutants see the same
#: environment as CI's test job (test.yml).
REQUIRED_SETUP_FRAGMENTS = (
    "apt-get install -y clang",
    # The pinned mold and the toolchain's components, never the distribution's
    # mold: `.cargo/config.toml` names mold and `make` checks its version.
    "make install-build-tools",
    "rustup target add wasm32-wasip2",
    # Fail closed: without an explicit strategy list, cargo-binstall falls
    # back to `cargo install`, which compiles the tool from source.
    "cargo binstall --no-confirm --strategies crate-meta-data,quick-install",
    "cargo-component@",
    "cargo-nextest@",
    "make build-github-tool-wasm",
    "./scripts/build-wasm-extensions.sh --channels",
)


def _load() -> dict[str, object]:
    """Parse the workflow file."""
    return yaml.safe_load(WORKFLOW_PATH.read_text(encoding="utf-8"))


def _triggers(workflow: dict[str, object]) -> dict[str, object]:
    """Return the ``on:`` mapping (PyYAML parses a bare key as True)."""
    triggers = workflow.get("on", workflow.get(True))
    assert isinstance(triggers, dict), "the workflow must declare an on: mapping"
    return triggers


#: Jobs this workflow declares. `mutation` is the caller these contracts
#: describe; `tests` and `e2e` carry the daily full-suite run that replaced the
#: hourly staging pipeline, and are asserted separately below.
EXPECTED_JOBS = ["mutation", "tests", "e2e", "report-failure"]


def _mutation_job(workflow: dict[str, object]) -> dict[str, object]:
    """Return the mutation calling job."""
    jobs = workflow.get("jobs")
    assert isinstance(jobs, dict), "the workflow must declare a jobs mapping"
    assert list(jobs) == EXPECTED_JOBS, (
        f"expected jobs {EXPECTED_JOBS}, found {list(jobs)}"
    )
    return jobs["mutation"]


def test_the_daily_full_suite_calls_the_developer_workflows() -> None:
    """Keep the coverage the removed staging pipeline was meant to give.

    The hourly staging suite ran `test.yml` and `e2e.yml` and threw the result
    away, because the job that consumed it could never run. Deleting it removed
    a cost, and would have removed a daily signal on `main` with it, so the two
    callers move here.
    """
    jobs = _load().get("jobs")
    assert isinstance(jobs, dict), "the workflow must declare a jobs mapping"
    for job_id, called in (("tests", "test.yml"), ("e2e", "e2e.yml")):
        job = jobs.get(job_id)
        assert isinstance(job, dict), f"jobs.{job_id} is missing"
        assert job.get("uses") == f"./.github/workflows/{called}", (
            f"jobs.{job_id} must call {called} directly, so the suite it runs "
            "is the same one a developer sees"
        )


def test_uses_reference_is_pinned_to_a_commit_sha() -> None:
    """The job must call mutation-cargo.yml pinned to a full commit SHA."""
    uses = _mutation_job(_load()).get("uses")
    assert uses is not None, "jobs.mutation.uses is missing"
    assert USES_RE.fullmatch(uses), (
        f"jobs.mutation.uses must reference "
        "leynos/shared-actions/.github/workflows/mutation-cargo.yml "
        f"pinned to a full 40-character lowercase-hex commit SHA (not a "
        f"branch or tag), got {uses!r}"
    )


def test_job_permissions_are_exactly_least_privilege() -> None:
    """The job grants contents: read and id-token: write, nothing broader."""
    permissions = _mutation_job(_load()).get("permissions")
    assert permissions == {"contents": "read", "id-token": "write"}, (
        "jobs.mutation.permissions must be exactly "
        f"{{'contents': 'read', 'id-token': 'write'}}, got {permissions!r}"
    )


def test_workflow_default_permissions_are_empty() -> None:
    """The workflow-level default token scope is empty."""
    workflow = _load()
    assert workflow.get("permissions") == {}, (
        f"top-level permissions must be an empty mapping, got "
        f"{workflow.get('permissions')!r}"
    )


def test_concurrency_serializes_per_ref_without_cancelling() -> None:
    """Runs queue per ref instead of cancelling one another."""
    concurrency = _load().get("concurrency")
    assert isinstance(concurrency, dict), "the workflow must declare concurrency"
    assert concurrency.get("group") == "mutation-testing-${{ github.ref }}", (
        f"concurrency.group must key on the triggering ref, got "
        f"{concurrency.get('group')!r}"
    )
    assert concurrency.get("cancel-in-progress") is False, (
        f"concurrency.cancel-in-progress must be false, got "
        f"{concurrency.get('cancel-in-progress')!r}"
    )


def test_triggers_keep_schedule_and_plain_dispatch() -> None:
    """The daily schedule stays; dispatch has no legacy branch input."""
    triggers = _triggers(_load())
    schedule = triggers.get("schedule")
    assert schedule == [{"cron": "50 10 * * *"}], (
        f"on.schedule must be the daily 10:50 UTC cron, got {schedule!r}"
    )
    assert "workflow_dispatch" in triggers, "on.workflow_dispatch is missing"
    dispatch = triggers.get("workflow_dispatch") or {}
    inputs = dispatch.get("inputs") or {}
    assert "branch" not in inputs, (
        "on.workflow_dispatch must not declare a branch input; the Actions "
        "run-workflow control selects the ref"
    )


def test_with_block_carries_the_caller_configuration() -> None:
    """The caller passes exactly the axinite-specific configuration."""
    with_block = _mutation_job(_load()).get("with")
    assert isinstance(with_block, dict), "jobs.mutation.with is missing"
    assert set(with_block) == {
        "paths",
        "exclude-globs",
        "extra-args",
        "shard-count",
        "setup-commands",
        "runner",
    }, (
        "jobs.mutation.with must set exactly paths, exclude-globs, "
        f"extra-args, shard-count, setup-commands and runner, got {sorted(with_block)}"
    )
    assert with_block.get("paths") == "src/", (
        "with.paths must scope mutation to the root crate only, keeping "
        "the out-of-workspace tools-src/ and channels-src/ crates (and the "
        "vendored grammers-crypto patch) out of scope, got "
        f"{with_block.get('paths')!r}"
    )
    excludes = with_block.get("exclude-globs")
    assert isinstance(excludes, str), "with.exclude-globs is missing"
    assert sorted(g.strip() for g in excludes.split(",")) == sorted(
        SCAFFOLDING_EXCLUDES
    ), f"with.exclude-globs must cover exactly {SCAFFOLDING_EXCLUDES}, got {excludes!r}"
    assert with_block.get("extra-args") == (
        "--workspace --features test-helpers,embedded-postgres "
        "--test-workspace=true "
        '--test-tool=nextest -- -E "not binary(schema_helpers_ui)"'
    ), (
        "with.extra-args must select every workspace package (the root "
        "manifest is itself a package, so cargo-mutants otherwise mutates "
        "the root package only and crates/ambient-fs is never mutated), "
        "mirror the CI default test leg "
        "(--features test-helpers,embedded-postgres), run workspace tests against each "
        "mutant, use nextest as the test tool (the boot-screen snapshot "
        "test needs process-per-test isolation, issue #237), and drop "
        "the schema_helpers_ui compile-contract binary, which has its own "
        "required workflow run, from per-mutant behavioural runs, got "
        f"{with_block.get('extra-args')!r}"
    )
    assert with_block.get("shard-count") == 8, (
        f"with.shard-count must be 8 (heavy wasmtime/libsql build; keep "
        f"dispatch legs inside the step timeout), got "
        f"{with_block.get('shard-count')!r}"
    )
    setup = with_block.get("setup-commands")
    assert isinstance(setup, str), "with.setup-commands is missing"
    for fragment in REQUIRED_SETUP_FRAGMENTS:
        assert fragment in setup, (
            f"with.setup-commands must run {fragment!r} to mirror the CI "
            f"test environment, got {setup!r}"
        )
