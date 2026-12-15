"""Behaviour of the boundary-job selection the verifier depends on.

A verifier-only re-run increments the verifier's attempt while the boundary
job keeps the attempt it already succeeded in. The run-level jobs endpoint
reports only each job's latest attempt, so `verify-marker` reads the
attempt-scoped listing and hands it to `scripts/select_boundary_job.py`. These
tests drive that script against fixture listings rather than checking that the
workflow text mentions a command, so a reversed sort, a dropped name filter or
a lost page would fail here.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import json
import sys
import typing as typ
from pathlib import Path

import pytest

ROOT: typ.Final[Path] = Path(__file__).resolve().parents[2]
SCRIPTS: typ.Final[Path] = ROOT / "scripts"

# The scripts dir has no `__init__.py`; the selector imports its checks module
# by module name from the same directory, so the tests do the same.
sys.path.insert(0, str(SCRIPTS))

import select_boundary_job as selector  # noqa: E402

BOUNDARY_NAME = "Telemetry boundary (failing step)"
VERIFIER_NAME = "Verify the telemetry marker"

Job = dict[str, object]


def _job_entry(
    job_id: int, name: str, attempt: int, started_at: str
) -> Job:
    """Return one job as the attempt-scoped listing reports it."""
    return {
        "id": job_id,
        "name": name,
        "run_attempt": attempt,
        "started_at": started_at,
    }


@pytest.mark.parametrize(
    ("listing", "attempt", "expected"),
    [
        pytest.param(
            {
                "jobs": [
                    _job_entry(1, VERIFIER_NAME, 1, "2026-01-01T00:00:10Z"),
                    _job_entry(2, BOUNDARY_NAME, 1, "2026-01-01T00:00:00Z"),
                ]
            },
            1,
            2,
            id="both-ran-in-attempt-1",
        ),
        pytest.param(
            {
                "jobs": [
                    _job_entry(1, BOUNDARY_NAME, 1, "2026-01-01T00:00:00Z"),
                    _job_entry(2, VERIFIER_NAME, 2, "2026-01-01T00:10:00Z"),
                    _job_entry(3, BOUNDARY_NAME, 2, "2026-01-01T00:10:05Z"),
                ]
            },
            2,
            1,
            id="verifier-only-rerun-prefers-the-real-execution",
        ),
        pytest.param(
            {
                "jobs": [
                    _job_entry(1, BOUNDARY_NAME, 2, "2026-01-01T00:00:00Z"),
                    _job_entry(2, VERIFIER_NAME, 2, "2026-01-01T00:10:00Z"),
                ]
            },
            2,
            1,
            id="both-ran-in-attempt-2",
        ),
        pytest.param(
            {
                "jobs": [
                    _job_entry(1, "Some other job", 1, "2026-01-01T00:00:00Z"),
                    _job_entry(2, BOUNDARY_NAME, 1, "2026-01-01T00:00:30Z"),
                ]
            },
            1,
            2,
            id="other-names-are-ignored",
        ),
        pytest.param(
            [
                {"jobs": [_job_entry(1, VERIFIER_NAME, 2, "2026-01-01T00:00:00Z")]},
                {"jobs": [_job_entry(2, BOUNDARY_NAME, 2, "2026-01-01T00:00:00Z")]},
            ],
            2,
            2,
            id="pagination-pages-are-merged",
        ),
    ],
)
def test_the_selector_picks_the_boundary_execution(
    listing: object, attempt: int, expected: int
) -> None:
    """The selection follows behaviour, not the text of the workflow."""
    job = selector.selected_job(listing, BOUNDARY_NAME, str(attempt))
    assert job is not None, "a boundary execution should have been selected"
    assert job["id"] == expected, f"selected {job['id']}, expected {expected}"


@pytest.mark.parametrize(
    "listing",
    [
        pytest.param({"jobs": []}, id="empty"),
        pytest.param(
            {"jobs": [_job_entry(1, VERIFIER_NAME, 1, "2026-01-01T00:00:00Z")]},
            id="only-the-verifier",
        ),
        pytest.param(
            {"jobs": [_job_entry(1, "Some other job", 1, "2026-01-01T00:00:00Z")]},
            id="another-name",
        ),
        pytest.param(
            {
                "jobs": [
                    _job_entry(1, BOUNDARY_NAME, 1, "2026-01-01T00:00:00Z"),
                    _job_entry(2, BOUNDARY_NAME, 1, "2026-01-01T00:00:00Z"),
                ]
            },
            id="two-executions-with-one-start",
        ),
        pytest.param({"not-jobs": []}, id="malformed"),
    ],
)
def test_the_selector_refuses_an_unusable_listing(listing: object) -> None:
    """No execution, or two that cannot be told apart, is refused."""
    assert selector.selected_job(listing, BOUNDARY_NAME, "1") is None


def test_the_selector_prints_the_job_id(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """The script prints the chosen id and refuses a listing with none."""
    listing_path = tmp_path / "jobs.json"
    listing_path.write_text(
        json.dumps(
            {"jobs": [_job_entry(7, BOUNDARY_NAME, 1, "2026-01-01T00:00:00Z")]}
        ),
        encoding="utf-8",
    )
    assert selector.main([str(listing_path), BOUNDARY_NAME, "1"]) == 0
    assert capsys.readouterr().out.strip() == "7"
    missing = tmp_path / "empty.json"
    missing.write_text(json.dumps({"jobs": []}), encoding="utf-8")
    with pytest.raises(SystemExit):
        selector.main([str(missing), BOUNDARY_NAME, "1"])


def test_the_selector_refuses_a_missing_listing(tmp_path: Path) -> None:
    """A listing that cannot be read is reported, not guessed at."""
    with pytest.raises(SystemExit):
        selector.main([str(tmp_path / "absent.json"), BOUNDARY_NAME, "1"])


@pytest.mark.parametrize(
    ("repository", "job_id", "expected"),
    [
        (
            "leynos/axinite",
            "152604576138",
            "repos/leynos/axinite/actions/jobs/152604576138/logs",
        ),
        ("o/r", "1", "repos/o/r/actions/jobs/1/logs"),
    ],
    ids=["real-shape", "minimal"],
)
def test_the_log_path_for_a_known_job(
    repository: str, job_id: str, expected: str
) -> None:
    """The exact URL is asserted, not just a substring of it."""
    assert selector.log_url(repository, job_id) == expected


def test_the_log_path_flag_prints_the_url(
    capsys: pytest.CaptureFixture[str],
) -> None:
    """The workflow's form prints the exact URL for a known job."""
    assert selector.main(["--log-path", "leynos/axinite", "42"]) == 0
    assert (
        capsys.readouterr().out.strip()
        == "repos/leynos/axinite/actions/jobs/42/logs"
    )


def test_a_paginated_listing_is_read_as_one_array(tmp_path: Path) -> None:
    """`gh api --paginate --slurp` yields one JSON array of pages."""
    listing_path = tmp_path / "jobs.json"
    listing_path.write_text(
        json.dumps(
            [
                {
                    "jobs": [
                        _job_entry(1, VERIFIER_NAME, 2, "2026-01-01T00:00:00Z"),
                        _job_entry(2, BOUNDARY_NAME, 2, "2026-01-01T00:00:05Z"),
                    ]
                },
                {"jobs": [_job_entry(3, "Some other job", 2, "2026-01-01T00:00:00Z")]},
            ]
        ),
        encoding="utf-8",
    )
    selected = selector.selected_job(
        json.loads(listing_path.read_text(encoding="utf-8")), BOUNDARY_NAME, "2"
    )
    assert selected is not None, "the boundary job should be found across pages"
    assert selected["id"] == 2