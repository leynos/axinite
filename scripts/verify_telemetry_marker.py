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
from collections import abc
from pathlib import Path

import telemetry_record_checks as checks

#: Identity field that names the run attempt, as opposed to the generic
#: ``GITHUB_RUN_ATTEMPT``, which GitHub does not let a step override.
ATTEMPT_FIELD = "attempt"


def read_log(path: Path) -> str:
    """Return the job log at *path*, replacing undecodable bytes.

    Parameters
    ----------
    path
        The downloaded job log.

    Returns
    -------
    str
        The log text.

    Raises
    ------
    SystemExit
        If the file cannot be read.
    """
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        raise SystemExit(f"cannot read the job log at {path}: {exc}") from exc


def main(environ: abc.Mapping[str, str] | None = None) -> int:
    """Assert the boundary job emitted exactly one expected record.

    Parameters
    ----------
    environ
        The environment to read. Defaults to ``os.environ``; tests pass a
        mapping of their own.

    Returns
    -------
    int
        Zero when the log carries exactly one sound record.

    Raises
    ------
    SystemExit
        If a required variable or file is missing, or the log is wrong.
    """
    source = os.environ if environ is None else environ
    log_text = read_log(Path(checks.required("LOG_PATH", source)))
    expected = {
        field: checks.required(variable, source)
        for field, variable in checks.IDENTITY.items()
        if field not in {"job", ATTEMPT_FIELD}
    }
    expected["job"] = checks.required("BOUNDARY_JOB", source)
    # The boundary job's own attempt. It is read from a dedicated input
    # because a verifier-only re-run increments ``GITHUB_RUN_ATTEMPT`` and
    # GitHub does not let a step override that variable.
    expected[ATTEMPT_FIELD] = checks.required("BOUNDARY_ATTEMPT", source)
    problems = checks.emitted_problems(log_text, expected)
    if problems:
        raise SystemExit("\n".join(problems))
    print("CI telemetry marker verified: exactly one record")
    return 0


if __name__ == "__main__":
    sys.exit(main())