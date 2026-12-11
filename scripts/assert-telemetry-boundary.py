#!/usr/bin/env python3
"""Assert the telemetry boundary job produced one expected record.

The workflow ``.github/workflows/ci-telemetry-boundary.yml`` runs the pinned
``ci-telemetry-start``, ``sccache-report`` and ``ci-telemetry-finish`` actions
in a job whose middle step fails on purpose. This script reads what the finish
action published and fails the boundary job when the failure path did not
produce the record the central collector depends on.

``ci-telemetry-finish`` exposes ``record-path``, the same JSON its marker line
carries without the ``DF12_CI_TELEMETRY`` prefix. One finish invocation writes
one record, and ``json.loads`` refuses a file holding more than one document,
so a single parsed object is the record-count assertion. The marker line
itself is printed by the action and covered by that action's own tests.

Run it from the boundary job; it is not part of the regular test suite.
"""

from __future__ import annotations

import json
import os
import sys
import typing as typ
from pathlib import Path

SCHEMA = 1
EVENT = "ci_runner_telemetry"
SAMPLER = "proc-stat"

#: Record field to the GitHub variable it must echo.
IDENTITY = {
    "repository": "GITHUB_REPOSITORY",
    "workflow": "GITHUB_WORKFLOW",
    "job": "GITHUB_JOB",
    "run_id": "GITHUB_RUN_ID",
    "attempt": "GITHUB_RUN_ATTEMPT",
    "sha": "GITHUB_SHA",
}

#: Fields the record carries as null when no sccache server was started.
SCCACHE_NULL = (
    "sccache_stats_source",
    "sccache_stats_problem",
    "sccache_compile_requests",
    "sccache_hits",
    "sccache_misses",
    "sccache_hit_ratio",
    "sccache_cacheable_ratio",
)

def required(name: str) -> str:
    """Return a required environment variable, or fail naming it."""
    value = os.environ.get(name, "")
    if not value:
        raise SystemExit(f"{name} is empty; the boundary job did not publish it")
    return value


def check(condition: object, message: str) -> None:
    """Exit non-zero with *message* unless *condition* is truthy."""
    if not condition:
        raise SystemExit(message)


def number(value: object) -> bool:
    """Report whether *value* is an int or float, excluding booleans."""
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def read_record(path: Path) -> dict[str, typ.Any]:
    """Return the single JSON object stored at *path*."""
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise SystemExit(f"cannot read the telemetry record at {path}: {exc}") from exc
    try:
        record = json.loads(text)
    except ValueError as exc:
        raise SystemExit(f"the telemetry record at {path} is not one JSON document") from exc
    check(isinstance(record, dict), f"the telemetry record at {path} is not an object")
    return record


def check_failure_path(record: dict[str, typ.Any]) -> None:
    """Assert the deliberate failure happened and finish still reported."""
    check(
        required("FAILURE_OUTCOME") == "failure",
        "the deliberate step did not fail, so the boundary test proved nothing",
    )
    check(
        required("FINISH_OUTCOME") == "success",
        "the finish step did not run successfully after the failing step",
    )
    check(
        required("SCCACHE_OUTCOME") == "success",
        "the sccache report step did not run successfully after the failing step",
    )
    check(
        required("SCCACHE_REPORTED") == "false",
        "sccache-report reported statistics although no sccache is installed",
    )
    check(
        record.get("sampler") == SAMPLER,
        f"the record's sampler is {record.get('sampler')!r}, expected {SAMPLER!r}",
    )
    check(
        required("SAMPLER") == SAMPLER,
        "the finish action's sampler output is "
        f"{required('SAMPLER')!r}, expected {SAMPLER!r}",
    )


def check_identity(record: dict[str, typ.Any]) -> None:
    """Assert the record names this repository, workflow, job and run."""
    check(record.get("schema") == SCHEMA, f"the record's schema is {record.get('schema')!r}")
    check(record.get("event") == EVENT, f"the record's event is {record.get('event')!r}")
    for field, variable in IDENTITY.items():
        expected = required(variable)
        check(
            str(record.get(field)) == expected,
            f"the record's {field} is {record.get(field)!r}, expected {expected!r}",
        )


def check_measurements(record: dict[str, typ.Any]) -> None:
    """Assert the record carries the sampled machine's shape and values."""
    check(
        isinstance(record.get("nproc"), int) and record["nproc"] >= 1,
        f"the record's nproc is {record.get('nproc')!r}",
    )
    check(
        isinstance(record.get("sample_count"), int) and record["sample_count"] >= 2,
        f"the record's sample_count is {record.get('sample_count')!r}; the sampler "
        "did not take the two samples an interval needs",
    )
    check(
        isinstance(record.get("interval_seconds"), int)
        and record["interval_seconds"] >= 1,
        f"the record's interval_seconds is {record.get('interval_seconds')!r}",
    )
    for field in ("cpu_busy_cores_avg", "cpu_core_seconds", "peak_memory_mib"):
        check(
            number(record.get(field)),
            f"the record's {field} is {record.get(field)!r}; the sampler did not "
            "measure the machine",
        )
    disk = record.get("min_free_disk_mib")
    check(
        number(disk) and disk > 0,
        f"the record's min_free_disk_mib is {disk!r}",
    )


def check_sccache(record: dict[str, typ.Any]) -> None:
    """Assert the record carries the documented shape for a job with no cache."""
    check(
        record.get("sccache_status") == "absent",
        f"the record's sccache_status is {record.get('sccache_status')!r}, "
        "expected 'absent' on a job that installs no sccache",
    )
    for field in SCCACHE_NULL:
        check(
            record.get(field) is None,
            f"the record's {field} is {record.get(field)!r}; a job without "
            "sccache must report null, not zeros",
        )


def main() -> int:
    """Run every assertion against the published record."""
    record = read_record(Path(required("RECORD_PATH")))
    check_failure_path(record)
    check_identity(record)
    check_measurements(record)
    check_sccache(record)
    print("CI telemetry boundary record verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())