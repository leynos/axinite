"""The boundary scripts' entry points, driven with a record and a job log.

`assert_telemetry_boundary.py` and `verify_telemetry_marker.py` are the two
scripts the boundary workflow runs. Their pure checks live in
`telemetry_record_checks.py` and are covered by `ci_telemetry_boundary_test.py`;
these tests drive each script's `main()` so that removing a check from the
wiring fails here rather than passing on the helper tests alone.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import importlib
import json
import sys
import typing as typ
from pathlib import Path

import pytest

ROOT: typ.Final[Path] = Path(__file__).resolve().parents[2]
SCRIPTS: typ.Final[Path] = ROOT / "scripts"

# The scripts dir has no `__init__.py`; each script imports its checks module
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


@pytest.mark.parametrize(
    ("name", "value"),
    [
        ("FAILURE_OUTCOME", "success"),
        ("FINISH_OUTCOME", "failure"),
        ("SCCACHE_OUTCOME", "failure"),
        ("SCCACHE_REPORTED", "true"),
        ("SAMPLER", "busy-cores"),
    ],
)
def test_the_assert_script_refuses_a_wrong_harness_outcome(
    boundary_env: tuple[Path, dict[str, str]], name: str, value: str
) -> None:
    """The failure-path proof is enforced at the entry point, not just in helpers.

    Deleting the `failure_path_problems` call from `main` would leave the
    record valid, so only this test catches its removal.
    """
    _, environ = boundary_env
    environ[name] = value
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


def test_the_marker_script_refuses_a_log_with_no_marker(
    marker_env: tuple[Path, dict[str, str]],
) -> None:
    """Deleting the emitted-problems call from `main` must not pass.

    A log without any marker is refused only by `emitted_problems`, so this
    exercises that wiring rather than the pure helper alone.
    """
    log_path, environ = marker_env
    log_path.write_text("a job log with no marker\n", encoding="utf-8")
    with pytest.raises(SystemExit):
        marker_script.main(environ)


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
