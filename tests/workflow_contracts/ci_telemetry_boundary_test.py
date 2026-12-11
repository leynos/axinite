"""Contracts for the workflow that exercises the telemetry actions themselves.

The telemetry contract reads the instrumented workflows, so it proves the
steps are wired but never runs them. `ci-telemetry-boundary.yml` is the one
place the pinned actions run end to end, around a step that fails on purpose.
Its first job asserts the record file the finish action publishes; its second
job downloads the completed log and asserts the collector-visible marker,
because a step cannot read another step's log.

These tests keep that harness in place and exercise the shared checks with a
missing marker, a duplicate marker, an incomplete sccache shape and a non-null
absent-cache count, so each refusal is proven rather than assumed.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import json
import sys
import typing as typ
from pathlib import Path

import pytest
import yaml
from _telemetry import FINISH, REPORT, START

ROOT: typ.Final[Path] = Path(__file__).resolve().parents[2]
SCRIPTS: typ.Final[Path] = ROOT / "scripts"
WORKFLOW_PATH: typ.Final[Path] = (
    ROOT / ".github" / "workflows" / "ci-telemetry-boundary.yml"
)

# The scripts dir has no `__init__.py`; the verifier imports its checks module
# by module name from the same directory, so the tests do the same.
sys.path.insert(0, str(SCRIPTS))

import telemetry_record_checks as checks  # noqa: E402

EXPECTED: dict[str, str] = {
    "repository": "leynos/axinite",
    "workflow": "CI Telemetry Boundary",
    "job": "telemetry-boundary",
    "run_id": "48682857513",
    "attempt": "1",
    "sha": "aaed14c2a1b51e84d23808d294110abe346426e5",
}


def _workflow() -> dict[str, object]:
    """Parse the boundary workflow."""
    document = yaml.safe_load(WORKFLOW_PATH.read_text(encoding="utf-8"))
    assert isinstance(document, dict), "the boundary workflow must parse as a mapping"
    return document


def _jobs() -> dict[str, object]:
    """Return the workflow's jobs mapping."""
    jobs = _workflow().get("jobs")
    assert isinstance(jobs, dict), "the boundary workflow must declare a jobs mapping"
    return jobs


def _job(job_id: str) -> dict[str, object]:
    """Return one job body."""
    job = _jobs().get(job_id)
    assert isinstance(job, dict), f"the workflow must declare {job_id}"
    return job


def _steps(job_id: str) -> list[dict[str, object]]:
    """Return a job's ordered step mappings."""
    steps = _job(job_id).get("steps")
    assert isinstance(steps, list), f"{job_id} must declare steps"
    assert all(isinstance(step, dict) for step in steps), (
        f"every {job_id} step must be a mapping"
    )
    return [step for step in steps if isinstance(step, dict)]


def _named(job_id: str, name: str) -> dict[str, object]:
    """Return the one step named *name* in *job_id*."""
    matches = [step for step in _steps(job_id) if step.get("name") == name]
    assert len(matches) == 1, f"expected exactly one {name!r} step in {job_id}"
    return matches[0]


def _record() -> dict[str, object]:
    """Return a record shaped like the boundary job's."""
    record: dict[str, object] = {
        "schema": 1,
        "event": "ci_runner_telemetry",
        "sampler": "proc-stat",
        "repository": EXPECTED["repository"],
        "workflow": EXPECTED["workflow"],
        "job": EXPECTED["job"],
        "run_id": int(EXPECTED["run_id"]),
        "attempt": int(EXPECTED["attempt"]),
        "sha": EXPECTED["sha"],
        "nproc": 4,
        "clk_tck": 100,
        "interval_seconds": 1,
        "sample_count": 5,
        "wall_seconds": 3.321,
        "cpu_busy_cores_avg": 0.208,
        "cpu_busy_cores_p95": 0.6838,
        "cpu_busy_cores_max": 0.6838,
        "cpu_core_seconds": 0.69,
        "cpu_efficiency": 0.0519,
        "cpu_saturation_fraction": 0.0,
        "cpu_steal_fraction": 0.0,
        "peak_memory_mib": 939,
        "mem_total_mib": 15983,
        "min_free_disk_mib": 88806,
        "runner_arch": "X64",
        "runner_name": "GitHub Actions 1000584865",
        "runner_os": "Linux",
    }
    record.update(dict.fromkeys(checks.SCCACHE_FIELDS))
    record["sccache_status"] = "absent"
    return record


def _log(record: dict[str, object]) -> str:
    """Return a job log carrying one marker for *record*."""
    return (
        "2026-12-11T00:35:30.8695018Z "
        f"{checks.MARKER}{json.dumps(record, sort_keys=True)}\n"
    )


def test_the_boundary_job_runs_the_pinned_actions_around_a_failure() -> None:
    """The harness fails a step, then proves finish still reported."""
    workflow = _workflow()
    assert workflow.get("on", {}).keys() >= {"pull_request"}, (
        "the boundary workflow must run for pull requests"
    )
    permissions = workflow.get("permissions")
    assert isinstance(permissions, dict), "the workflow must declare permissions"
    assert permissions.get("actions") == "read", (
        "the verifier job reads the boundary job's log through the Actions API"
    )

    job = _job("telemetry-boundary")
    assert job.get("runs-on") == "ubuntu-latest", (
        "the boundary job installs and compiles nothing, so it takes the "
        "hosted pool"
    )
    timeout = job.get("timeout-minutes")
    assert isinstance(timeout, int) and 0 < timeout <= 120, (
        f"the boundary job must bound its runtime; timeout is {timeout!r}"
    )

    fail = _named("telemetry-boundary", "Fail on purpose")
    assert fail.get("continue-on-error") is True, (
        "the deliberate failure must not fail the harness job, or the "
        "boundary check stays red"
    )
    assert "exit 1" in str(fail.get("run", "")), "the deliberate step must fail"

    start = _named("telemetry-boundary", "Start CI telemetry")
    assert start.get("uses") == START, "the harness must run the pinned start action"
    report = _named("telemetry-boundary", "Report sccache statistics")
    assert report.get("uses") == REPORT, (
        "the harness must run the pinned sccache-report action"
    )
    assert str(report.get("if", "")).strip() == "always()", (
        "sccache stats must be reported on the failure path"
    )
    finish = _named("telemetry-boundary", "Report CI telemetry")
    assert finish.get("uses") == FINISH, "the harness must run the pinned finish action"
    assert str(finish.get("if", "")).strip() == "always()", (
        "finish must run under `if: always()`, which is the behaviour the "
        "boundary test exists to prove"
    )

    assertion = _named("telemetry-boundary", "Assert the telemetry record")
    assert str(assertion.get("if", "")).strip() == "always()", (
        "the assertion must run after the failing step and the finish step"
    )
    assert "scripts/assert_telemetry_boundary.py" in str(assertion.get("run", "")), (
        "the assertion step must run the boundary assertion script"
    )
    env = assertion.get("env")
    assert isinstance(env, dict), "the assertion step must pass the record's location"
    assert env.get("RECORD_PATH") == "${{ steps.finish.outputs.record-path }}", (
        "the assertion must read the record the finish action published"
    )


def test_the_verifier_job_reads_the_completed_log() -> None:
    """The collector-visible marker is checked in a second job."""
    assert set(_jobs()) == {"telemetry-boundary", "verify-marker"}, (
        "the boundary workflow must run the actions and then verify the marker"
    )
    job = _job("verify-marker")
    assert job.get("needs") == "telemetry-boundary", (
        "the verifier must wait for the boundary job to finish its log"
    )
    assert str(job.get("if", "")).strip() == "always()", (
        "the verifier must run even when the boundary job fails"
    )
    download = _named("verify-marker", "Download the boundary job log")
    assert "actions/jobs/" in str(download.get("run", "")), (
        "the verifier must download the completed job log through the API"
    )
    verify = _named("verify-marker", "Verify the emitted record")
    assert "scripts/verify_telemetry_marker.py" in str(verify.get("run", "")), (
        "the verifier must run the marker verification script"
    )


def test_a_complete_record_passes() -> None:
    """The documented record shape is accepted."""
    assert checks.telemetry_problems(_record(), EXPECTED) == []


def test_one_marker_passes() -> None:
    """One marker carrying the documented record is accepted."""
    assert checks.emitted_problems(_log(_record()), EXPECTED) == []


def test_a_missing_marker_is_refused() -> None:
    """A log without a marker gives the collector no record."""
    problems = checks.emitted_problems("nothing to see\n", EXPECTED)
    assert any("found 0" in problem for problem in problems), problems


def test_a_duplicate_marker_is_refused() -> None:
    """Two markers would give the collector two records for one job."""
    log = _log(_record()) + _log(_record())
    problems = checks.emitted_problems(log, EXPECTED)
    assert any("found 2" in problem for problem in problems), problems


def test_a_marker_that_is_not_json_is_refused() -> None:
    """An unparsable marker is not a record."""
    problems = checks.emitted_problems(f"{checks.MARKER}not-json\n", EXPECTED)
    assert any("did not parse" in problem for problem in problems), problems


@pytest.mark.parametrize("field", ["sccache_hits", "sccache_version", "sccache_raw"])
def test_a_missing_sccache_field_is_refused(field: str) -> None:
    """A field the action stopped emitting must not pass as null."""
    record = _record()
    del record[field]
    problems = checks.telemetry_problems(record, EXPECTED)
    assert any("lacks sccache fields" in problem for problem in problems), problems


@pytest.mark.parametrize("field", ["sccache_hits", "sccache_compile_requests"])
def test_an_absent_cache_count_must_be_null(field: str) -> None:
    """Zeros would read as a healthy but idle cache."""
    record = _record()
    record[field] = 0
    problems = checks.telemetry_problems(record, EXPECTED)
    assert any(field in problem for problem in problems), problems


def test_the_wrong_failure_outcome_is_refused() -> None:
    """A suite that did not force a failure proves nothing."""
    problems = checks.failure_path_problems(
        {
            "failure_outcome": "success",
            "finish_outcome": "success",
            "sccache_outcome": "success",
            "sccache_reported": "false",
            "sampler_output": "proc-stat",
        }
    )
    assert problems, "a passed deliberate step must be refused"