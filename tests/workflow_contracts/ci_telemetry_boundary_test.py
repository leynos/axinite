"""Contract for the workflow that exercises the telemetry actions themselves.

The telemetry contract reads the instrumented workflows, so it proves the
steps are wired but never runs them. `ci-telemetry-boundary.yml` is the one
place the pinned actions run end to end, around a step that fails on purpose.
This contract keeps that harness in place: the deliberate failure, the
unconditional finish, and the assertion step are each load-bearing, and a
deletion would otherwise leave every static check still green.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import typing as typ
from pathlib import Path

import yaml
from _telemetry import FINISH, REPORT, START

WORKFLOW_PATH: typ.Final[Path] = (
    Path(__file__).resolve().parents[2]
    / ".github"
    / "workflows"
    / "ci-telemetry-boundary.yml"
)


def _workflow() -> dict[str, object]:
    """Parse the boundary workflow."""
    document = yaml.safe_load(WORKFLOW_PATH.read_text(encoding="utf-8"))
    assert isinstance(document, dict), "the boundary workflow must parse as a mapping"
    return document


def _job() -> dict[str, object]:
    """Return the workflow's single job."""
    jobs = _workflow().get("jobs")
    assert isinstance(jobs, dict), "the boundary workflow must declare a jobs mapping"
    assert set(jobs) == {"telemetry-boundary"}, (
        "the boundary workflow must declare only telemetry-boundary; got "
        f"{sorted(jobs)}"
    )
    job = jobs["telemetry-boundary"]
    assert isinstance(job, dict), "telemetry-boundary must be a mapping"
    return job


def _steps() -> list[dict[str, object]]:
    """Return the boundary job's ordered step mappings."""
    steps = _job().get("steps")
    assert isinstance(steps, list), "telemetry-boundary must declare steps"
    assert all(isinstance(step, dict) for step in steps), (
        "every telemetry-boundary step must be a mapping"
    )
    return [step for step in steps if isinstance(step, dict)]


def _named(name: str) -> dict[str, object]:
    """Return the one step with *name*."""
    matches = [step for step in _steps() if step.get("name") == name]
    assert len(matches) == 1, f"expected exactly one {name!r} step"
    return matches[0]


def test_the_boundary_job_runs_the_pinned_actions_around_a_failure() -> None:
    """The harness fails a step, then proves finish still reported."""
    workflow = _workflow()
    assert workflow.get("on", {}).keys() >= {"pull_request"}, (
        "the boundary workflow must run for pull requests"
    )
    job = _job()
    assert job.get("runs-on") == "ubuntu-latest", (
        "the boundary job installs and compiles nothing, so it takes the "
        "hosted pool"
    )
    timeout = job.get("timeout-minutes")
    assert isinstance(timeout, int) and 0 < timeout <= 120, (
        f"the boundary job must bound its runtime; timeout is {timeout!r}"
    )

    fail = _named("Fail on purpose")
    assert fail.get("continue-on-error") is True, (
        "the deliberate failure must not fail the harness job, or the "
        "boundary check stays red"
    )
    assert "exit 1" in str(fail.get("run", "")), (
        "the deliberate step must actually fail"
    )

    start = _named("Start CI telemetry")
    assert start.get("uses") == START, "the harness must run the pinned start action"
    report = _named("Report sccache statistics")
    assert report.get("uses") == REPORT, (
        "the harness must run the pinned sccache-report action"
    )
    assert str(report.get("if", "")).strip() == "always()", (
        "sccache stats must be reported on the failure path"
    )
    finish = _named("Report CI telemetry")
    assert finish.get("uses") == FINISH, "the harness must run the pinned finish action"
    assert str(finish.get("if", "")).strip() == "always()", (
        "finish must run under `if: always()`, which is the behaviour the "
        "boundary test exists to prove"
    )

    assertion = _named("Assert the telemetry record")
    assert str(assertion.get("if", "")).strip() == "always()", (
        "the assertion must run after the failing step and the finish step"
    )
    assert "scripts/assert-telemetry-boundary.py" in str(assertion.get("run", "")), (
        "the assertion step must run the boundary assertion script"
    )
    env = assertion.get("env")
    assert isinstance(env, dict), "the assertion step must pass the record's location"
    assert env.get("RECORD_PATH") == "${{ steps.finish.outputs.record-path }}", (
        "the assertion must read the record the finish action published"
    )