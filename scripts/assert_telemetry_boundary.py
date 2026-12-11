#!/usr/bin/env python3
"""Assert the telemetry boundary job produced one complete record.

The ``telemetry-boundary`` job in ``.github/workflows/ci-telemetry-boundary.yml``
runs the pinned ``ci-telemetry-start``, ``sccache-report`` and
``ci-telemetry-finish`` actions around a step that fails on purpose. This
script reads what the finish action published and fails the job when the
failure path did not produce the record the central collector depends on.

It checks the JSON file the finish action exposes as ``record-path``. The
collector reads the marker line in the job log instead, so the second job of
the workflow, ``verify-marker``, reads that line with
``scripts/verify_telemetry_marker.py`` after this job ends. A step cannot read
another step's log, which is why the two surfaces are checked in two jobs.

Run it from the boundary job; it is not part of the regular test suite.
"""

from __future__ import annotations

import json
import os
import sys
import typing as typ
from pathlib import Path

import telemetry_record_checks as checks

#: Record field to the GitHub variable it must echo.
EXPECTED_IDENTITY = checks.IDENTITY


def required(name: str) -> str:
    """Return a required environment variable, or fail naming it."""
    value = os.environ.get(name, "")
    if not value:
        raise SystemExit(f"{name} is empty; the boundary job did not publish it")
    return value


def read_record(path: Path) -> dict[str, typ.Any]:
    """Return the single JSON object stored at *path*."""
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise SystemExit(f"cannot read the telemetry record at {path}: {exc}") from exc
    try:
        record = json.loads(text)
    except ValueError as exc:
        raise SystemExit(
            f"the telemetry record at {path} is not one JSON document"
        ) from exc
    if not isinstance(record, dict):
        raise SystemExit(f"the telemetry record at {path} is not an object")
    return record


def main() -> int:
    """Assert the failure path published one expected telemetry record."""
    record = read_record(Path(required("RECORD_PATH")))
    expected = {field: required(variable) for field, variable in EXPECTED_IDENTITY.items()}
    problems = checks.failure_path_problems(
        {
            "failure_outcome": required("FAILURE_OUTCOME"),
            "finish_outcome": required("FINISH_OUTCOME"),
            "sccache_outcome": required("SCCACHE_OUTCOME"),
            "sccache_reported": required("SCCACHE_REPORTED"),
            "sampler_output": required("SAMPLER"),
        }
    )
    problems.extend(checks.telemetry_problems(record, expected))
    if problems:
        raise SystemExit("\n".join(problems))
    print("CI telemetry boundary record file verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())