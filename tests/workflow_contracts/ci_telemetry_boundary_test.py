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

import importlib
import json
import sys
import typing as typ
from collections import abc
from pathlib import Path

import pytest
import yaml
from hypothesis import given, settings
from hypothesis import strategies as st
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

assert_script = importlib.import_module("assert_telemetry_boundary")
marker_script = importlib.import_module("verify_telemetry_marker")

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
    # PyYAML's YAML 1.1 loader parses an unquoted `on:` key as True, so look
    # for the quoted key first and fall back to the boolean form.
    triggers = workflow.get("on", workflow.get(True, {}))
    assert isinstance(triggers, dict) and triggers.keys() >= {"pull_request"}, (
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
    assert str(job.get("if", "")).strip() == "${{ !cancelled() }}", (
        "the verifier must run after a failed boundary job but not for a "
        "cancelled run, whose log may have stopped before finish"
    )
    download = _named("verify-marker", "Download the boundary job log")
    run_body = str(download.get("run", ""))
    # The URL itself is asserted exactly by the selection module's contract;
    # here the wiring is what matters.
    assert "--log-path" in run_body and '"${job_id}"' in run_body, (
        "the verifier must build the log URL from the selected job id"
    )
    assert "--allow-escape-sequences" in run_body, (
        "job logs carry colour codes, which gh refuses without the flag"
    )
    assert "--slurp" in run_body, (
        "paginated pages must arrive as one JSON array the selector reads"
    )
    verify = _named("verify-marker", "Verify the emitted record")
    assert "scripts/verify_telemetry_marker.py" in str(verify.get("run", "")), (
        "the verifier must run the marker verification script"
    )

    # The verifier copies the boundary job's display name and key, so hold
    # the copies to their sources; a rename would otherwise fail at run time.
    boundary = _job("telemetry-boundary")
    boundary_name = boundary.get("name")
    assert isinstance(boundary_name, str) and boundary_name, (
        "the boundary job must declare a display name"
    )
    job_env = job.get("env")
    assert isinstance(job_env, dict), "the verifier must declare a job env"
    assert job_env.get("JOB_NAME") == boundary_name, (
        "the verifier's JOB_NAME must match the boundary job's name"
    )
    verify_env = verify.get("env")
    assert isinstance(verify_env, dict), "the verify step must declare an env"
    assert verify_env.get("BOUNDARY_JOB") == "telemetry-boundary", (
        "the verifier's BOUNDARY_JOB must match the boundary job's key"
    )


def test_a_verifier_only_rerun_expects_the_boundary_attempt() -> None:
    """The record's attempt is the boundary job's, not the verifier's.

    Re-running only the failed verifier starts a new attempt for the verifier
    while the boundary job keeps the attempt it succeeded in, so the expected
    attempt must travel through the boundary job's output.
    """
    boundary = _job("telemetry-boundary")
    outputs = boundary.get("outputs")
    assert isinstance(outputs, dict), "the boundary job must expose its attempt"
    assert outputs.get("attempt") == "${{ steps.attempt.outputs.value }}", (
        "the attempt output must come from the step that records it"
    )
    record = _named("telemetry-boundary", "Record the run attempt")
    assert "GITHUB_RUN_ATTEMPT" in str(record.get("run", "")), (
        "the boundary job must record the attempt it ran in"
    )

    job = _job("verify-marker")
    job_env = job.get("env")
    assert isinstance(job_env, dict), "the verifier must declare a job env"
    expected = "${{ needs.telemetry-boundary.outputs.attempt }}"
    assert job_env.get("BOUNDARY_ATTEMPT") == expected, (
        "the verifier must take the boundary job's attempt, not its own"
    )
    download = _named("verify-marker", "Download the boundary job log")
    # The run-level jobs endpoint reports only each job's latest attempt, so
    # the lookup must be attempt-scoped, and the selection it feeds must be
    # the script whose behaviour is tested below.
    run_body = str(download.get("run", ""))
    assert "attempts/${attempt}/jobs" in run_body, (
        "log selection must read the attempt-scoped jobs listing"
    )
    assert "scripts/select_boundary_job.py" in run_body, (
        "the workflow must select the boundary execution through the tested "
        "script rather than inline jq"
    )
    assert '"${attempt}"' in run_body, (
        "the selection must be given the attempt it was read for"
    )
    verify = _named("verify-marker", "Verify the emitted record")
    verify_env = verify.get("env")
    assert isinstance(verify_env, dict), "the verify step must declare an env"
    assert verify_env.get("BOUNDARY_ATTEMPT") == "${{ env.BOUNDARY_ATTEMPT }}", (
        "the identity check must read the boundary job's attempt from its own "
        "input; GitHub refuses an override of GITHUB_RUN_ATTEMPT"
    )
    assert "GITHUB_RUN_ATTEMPT" not in verify_env, (
        "a step cannot override GITHUB_RUN_ATTEMPT, so it must not be set"
    )


def test_the_verifier_expects_the_boundary_attempt(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """The expected attempt comes from BOUNDARY_ATTEMPT, not the verifier's env.

    A verifier-only re-run raises `GITHUB_RUN_ATTEMPT` while the boundary job
    keeps the attempt its record echoes; GitHub refuses an override of the
    variable, so the verifier must read the expected value from its own input.
    """
    _, environ = marker_env
    environ["GITHUB_RUN_ATTEMPT"] = "2"
    assert marker_script.main(environ) == 0, "the boundary attempt must win"
    del environ["BOUNDARY_ATTEMPT"]
    with pytest.raises(SystemExit):
        marker_script.main(environ)


def test_a_complete_record_passes() -> None:
    """The documented record shape is accepted."""
    assert checks.telemetry_problems(_record(), EXPECTED) == [], "a complete record"


def test_one_marker_passes() -> None:
    """One marker carrying the documented record is accepted."""
    assert checks.emitted_problems(_log(_record()), EXPECTED) == [], "one marker"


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


@pytest.mark.parametrize("field", list(checks.RECORD_FIELDS))
def test_a_missing_record_field_is_refused(field: str) -> None:
    """Every required field is load-bearing, so none may pass as absent.

    The check covers the whole field list, so a field added to the documented
    record without a test still fails when it disappears.
    """
    record = _record()
    del record[field]
    problems = checks.telemetry_problems(record, EXPECTED)
    assert any(
        "the record lacks fields" in problem and field in problem
        for problem in problems
    ), problems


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


def _valid_outcomes() -> dict[str, str]:
    """Return the harness outcomes of a passing boundary run."""
    return {
        "failure_outcome": "failure",
        "finish_outcome": "success",
        "sccache_outcome": "success",
        "sccache_reported": "false",
        "sampler_output": "proc-stat",
    }


@pytest.mark.parametrize("field", sorted(EXPECTED))
def test_a_wrong_identity_is_refused(field: str) -> None:
    """A record that does not echo this run is refused, field by field."""
    record = _record()
    record[field] = "wrong"
    assert checks.identity_problems(record, EXPECTED), field
    assert checks.telemetry_problems(record, EXPECTED), field


@pytest.mark.parametrize(
    ("field", "value", "checker"),
    [
        ("nproc", 0, checks.bounds_problems),
        ("nproc", True, checks.bounds_problems),
        ("sample_count", 1, checks.sample_problems),
        ("interval_seconds", 0, checks.sample_problems),
        ("interval_seconds", True, checks.sample_problems),
        ("cpu_busy_cores_avg", "fast", checks.cpu_problems),
        ("peak_memory_mib", None, checks.cpu_problems),
        ("min_free_disk_mib", 0, checks.bounds_problems),
    ],
    ids=[
        "no-processors",
        "boolean-processors",
        "one-sample",
        "zero-interval",
        "boolean-interval",
        "non-numeric-cpu",
        "missing-memory",
        "empty-disk",
    ],
)
def test_a_wrong_measurement_is_refused(
    field: str,
    value: object,
    checker: abc.Callable[[dict[str, object]], list[str]],
) -> None:
    """Each measurement bound refuses a value outside it."""
    record = _record()
    record[field] = value
    assert checker(record), field
    assert checks.measurement_problems(record), field


@pytest.mark.parametrize(
    ("field", "value"),
    [("schema", 2), ("event", "other_event"), ("sampler", "container")],
    ids=["schema", "event", "sampler"],
)
def test_a_wrong_record_kind_is_refused(field: str, value: object) -> None:
    """A record of the wrong schema, event or sampler is refused."""
    record = _record()
    record[field] = value
    assert checks.telemetry_problems(record, EXPECTED), field


def test_a_present_cache_status_is_refused() -> None:
    """A job with no cache must not claim a started one."""
    record = _record()
    record["sccache_status"] = "present"
    assert checks.absent_sccache_problems(record)


def test_a_reported_cache_is_refused_by_the_report_check() -> None:
    """sccache-report must stand down when no sccache is installed."""
    outcomes = _valid_outcomes()
    outcomes["sccache_reported"] = "true"
    assert checks.sccache_report_problem(outcomes)


def test_a_wrong_sampler_output_is_refused_by_the_sampler_check() -> None:
    """The finish action's sampler output must be the sampled kind."""
    outcomes = _valid_outcomes()
    outcomes["sampler_output"] = "busy-cores"
    assert checks.sampler_problem(outcomes)


def test_a_marker_payload_that_is_not_an_object_is_refused() -> None:
    """A marker carrying a JSON array is not a record."""
    problems = checks.emitted_problems(f"{checks.MARKER}[1, 2]\n", EXPECTED)
    assert any("not a JSON object" in problem for problem in problems), problems


@pytest.fixture
def boundary_env(tmp_path: Path) -> tuple[Path, dict[str, str]]:
    """Return a record path and the environment the boundary job publishes."""
    record_path = tmp_path / "record.json"
    record_path.write_text(json.dumps(_record()), encoding="utf-8")
    environ = {
        "RECORD_PATH": str(record_path),
        "SAMPLER": "proc-stat",
        "FINISH_OUTCOME": "success",
        "FAILURE_OUTCOME": "failure",
        "SCCACHE_OUTCOME": "success",
        "SCCACHE_REPORTED": "false",
    }
    environ.update(
        {
            variable: EXPECTED[field]
            for field, variable in checks.IDENTITY.items()
        }
    )
    return record_path, environ


def test_the_assert_script_accepts_a_valid_record(
    boundary_env: tuple[Path, dict[str, str]],
) -> None:
    """The boundary assertion exits zero for the documented record."""
    _, environ = boundary_env
    assert assert_script.main(environ) == 0


def test_the_assert_script_refuses_a_wrong_identity(
    boundary_env: tuple[Path, dict[str, str]],
) -> None:
    """The boundary assertion refuses a record that names another run."""
    record_path, environ = boundary_env
    record = _record()
    record["sha"] = "0" * 40
    record_path.write_text(json.dumps(record), encoding="utf-8")
    with pytest.raises(SystemExit):
        assert_script.main(environ)


def test_the_assert_script_refuses_a_missing_path(
    boundary_env: tuple[Path, dict[str, str]],
) -> None:
    """A job that publishes no record path fails the assertion."""
    _, environ = boundary_env
    del environ["RECORD_PATH"]
    with pytest.raises(SystemExit):
        assert_script.main(environ)


def test_the_assert_script_refuses_an_unreadable_record(
    boundary_env: tuple[Path, dict[str, str]],
) -> None:
    """A missing record file fails the assertion."""
    record_path, environ = boundary_env
    record_path.unlink()
    with pytest.raises(SystemExit):
        assert_script.main(environ)


@pytest.fixture
def marker_env(tmp_path: Path) -> tuple[Path, dict[str, str]]:
    """Return a log path and the environment the verifier job publishes."""
    log_path = tmp_path / "job.log"
    log_path.write_text(_log(_record()), encoding="utf-8")
    environ = {
        "LOG_PATH": str(log_path),
        "BOUNDARY_JOB": EXPECTED["job"],
        "BOUNDARY_ATTEMPT": EXPECTED["attempt"],
    }
    environ.update(
        {
            variable: EXPECTED[field]
            for field, variable in checks.IDENTITY.items()
            if field not in {"job", "attempt"}
        }
    )
    return log_path, environ


def test_the_marker_script_accepts_one_marker(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """The marker verifier exits zero for exactly one valid record."""
    _, environ = marker_env
    assert marker_script.main(environ) == 0


def test_the_marker_script_refuses_a_duplicate_marker(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """Two markers give the collector two records for one job."""
    log_path, environ = marker_env
    log_path.write_text(_log(_record()) + _log(_record()), encoding="utf-8")
    with pytest.raises(SystemExit):
        marker_script.main(environ)


def test_the_marker_script_refuses_a_missing_path(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """A job that publishes no log path fails the verifier."""
    _, environ = marker_env
    del environ["LOG_PATH"]
    with pytest.raises(SystemExit):
        marker_script.main(environ)


def test_the_marker_script_refuses_an_unreadable_log(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """A missing log file fails the verifier."""
    log_path, environ = marker_env
    log_path.unlink()
    with pytest.raises(SystemExit):
        marker_script.main(environ)


# --- generated inputs --------------------------------------------------------
#
# The named cases above are the readable specification. These properties check
# the same rules over a wide input space, so a rule that only happens to hold
# for the examples is caught.

#: Integers and floats, plus the values a wrong producer might emit instead.
NUMBERS = st.one_of(
    st.integers(),
    st.floats(allow_nan=False, allow_infinity=False),
    st.booleans(),
    st.none(),
    st.text(max_size=4),
)


@settings(max_examples=200, deadline=None)
@given(st.integers(), st.integers())
def test_a_bound_is_accepted_exactly_inside_its_range(
    nproc: int, disk: int
) -> None:
    """Each bound is refused on its own, so neither masks the other."""
    record = _record()
    record["nproc"] = nproc
    problems = checks.bounds_problems(record)
    if nproc >= 1:
        assert problems == [], problems
    else:
        assert problems == [f"nproc is {nproc!r}"], problems

    record = _record()
    record["min_free_disk_mib"] = disk
    problems = checks.bounds_problems(record)
    if disk > 0:
        assert problems == [], problems
    else:
        assert problems == [f"min_free_disk_mib is {disk!r}"], problems


@settings(max_examples=200, deadline=None)
@given(st.integers(), st.integers())
def test_a_sample_span_needs_two_samples(count: int, interval: int) -> None:
    """`sample_problems` refuses fewer than two samples or a zero interval."""
    record = _record()
    record["sample_count"] = count
    record["interval_seconds"] = interval
    problems = checks.sample_problems(record)
    assert bool(problems) == (count < 2 or interval < 1), (count, interval, problems)


@settings(max_examples=200, deadline=None)
@given(NUMBERS)
def test_a_non_number_cpu_value_is_refused(value: object) -> None:
    """A CPU value that is not a real number is refused, booleans included."""
    record = _record()
    record["cpu_busy_cores_avg"] = value
    problems = checks.cpu_problems(record)
    expected = not checks.is_number(value)
    assert bool(problems) == expected, (value, problems)


#: Every character Python treats as a line boundary, `str.splitlines` included.
LINE_BREAKS = frozenset("\n\r\v\f\x1c\x1d\x1e\x85\u2028\u2029")
LINE_SAFE_CHARACTERS = st.characters(
    blacklist_categories=("Cc", "Cs"),
    blacklist_characters=LINE_BREAKS,
)

#: Payloads without any line break, so each generated payload stays one line.
LINE_SAFE = st.text(alphabet=LINE_SAFE_CHARACTERS, max_size=8)


@settings(max_examples=200, deadline=None)
@given(st.lists(LINE_SAFE, max_size=6))
def test_only_line_payloads_after_the_marker_are_parsed(lines: list[str]) -> None:
    """`marker_payloads` reads the text after the marker on each line."""
    log = "\n".join(f"{checks.MARKER}{line}" for line in lines)
    assert not any(character in line for line in lines for character in LINE_BREAKS)
    payloads, problems = checks.marker_payloads(log)
    parsed = sum(1 for line in lines if _is_json_object(line))
    assert len(payloads) == parsed, (lines, payloads, problems)
    assert len(problems) == len(lines) - parsed, (lines, problems)


def _is_json_object(text: str) -> bool:
    """Report whether *text* parses as a JSON object."""
    try:
        return isinstance(json.loads(text), dict)
    except ValueError:
        return False


@settings(max_examples=100, deadline=None)
@given(st.lists(LINE_SAFE, max_size=4))
def test_a_log_with_one_sound_marker_is_accepted(lines: list[str]) -> None:
    """Surrounding log text never changes the single-marker verdict."""
    noise = "\n".join(line.replace(checks.MARKER, "") for line in lines)
    log = f"{noise}\n{checks.MARKER}{json.dumps(_record())}\n{noise}\n"
    assert checks.emitted_problems(log, EXPECTED) == [], log


@pytest.mark.parametrize("separator", ["\u2028", "\u2029"], ids=["ls", "ps"])
def test_the_parser_splits_on_the_generated_line_separators(
    separator: str,
) -> None:
    """The separators the strategy excludes are line breaks to the parser.

    `str.splitlines` treats U+2028 and U+2029 as boundaries, so generating
    them would let the parser and a per-line oracle disagree. This pins the
    reason the strategy excludes them.
    """
    log = f"{checks.MARKER}\"a{separator}b\"\n"
    assert len(log.splitlines()) == 2, log.splitlines()
    payloads, problems = checks.marker_payloads(log)
    assert payloads == [], (payloads, problems)
    assert len(problems) == 1, problems
