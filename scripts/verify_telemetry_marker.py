#!/usr/bin/env python3
"""Assert the boundary job's log carries exactly one telemetry record.

The central collector reads one ``DF12_CI_TELEMETRY {json}`` line from each
job log. The ``verify-marker`` job in
``.github/workflows/ci-telemetry-boundary.yml`` downloads the
``telemetry-boundary`` job's log after that job ends and runs this script,
because a step cannot read another step's log.

This is the only check that sees the surface the collector follows. A missing
marker, a duplicate marker, or a marker whose payload is not the documented
record all fail here even when the record file the finish action published was
valid, so both surfaces are asserted rather than one standing in for the other.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

import telemetry_record_checks as checks


def required(name: str) -> str:
    """Return a required environment variable, or fail naming it."""
    value = os.environ.get(name, "")
    if not value:
        raise SystemExit(f"{name} is empty; the verifier job did not publish it")
    return value


def read_log(path: Path) -> str:
    """Return the job log at *path*, replacing undecodable bytes."""
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        raise SystemExit(f"cannot read the job log at {path}: {exc}") from exc


def main() -> int:
    """Assert the boundary job emitted exactly one expected record."""
    log_text = read_log(Path(required("LOG_PATH")))
    expected = {
        field: required(variable)
        for field, variable in checks.IDENTITY.items()
        if field != "job"
    }
    expected["job"] = required("BOUNDARY_JOB")
    problems = checks.emitted_problems(log_text, expected)
    if problems:
        raise SystemExit("\n".join(problems))
    print("CI telemetry marker verified: exactly one record")
    return 0


if __name__ == "__main__":
    sys.exit(main())