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
from collections import abc
from pathlib import Path

import telemetry_record_checks as checks


def read_record(path: Path) -> dict[str, typ.Any]:
    """Return the single JSON object stored at *path*.

    Parameters
    ----------
    path
        The record file the finish action published.

    Returns
    -------
    dict
        The parsed record.

    Raises
    ------
    SystemExit
        If the file cannot be read, is not one JSON document, or is not an
        object.
    """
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


def main(environ: abc.Mapping[str, str] | None = None) -> int:
    """Assert the failure path published one expected telemetry record.

    Parameters
    ----------
    environ
        The environment to read. Defaults to ``os.environ``; tests pass a
        mapping of their own.

    Returns
    -------
    int
        Zero when every assertion holds.

    Raises
    ------
    SystemExit
        If a required variable or file is missing, or the record check fails.
    """
    source = os.environ if environ is None else environ
    record = read_record(Path(checks.required("RECORD_PATH", source)))
    expected = {
        field: checks.required(variable, source)
        for field, variable in checks.IDENTITY.items()
    }
    problems = checks.failure_path_problems(
        {
            "failure_outcome": checks.required("FAILURE_OUTCOME", source),
            "finish_outcome": checks.required("FINISH_OUTCOME", source),
            "sccache_outcome": checks.required("SCCACHE_OUTCOME", source),
            "sccache_reported": checks.required("SCCACHE_REPORTED", source),
            "sampler_output": checks.required("SAMPLER", source),
        }
    )
    problems.extend(checks.telemetry_problems(record, expected))
    if problems:
        raise SystemExit("\n".join(problems))
    print("CI telemetry boundary record file verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())