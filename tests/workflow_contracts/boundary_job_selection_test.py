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
from hypothesis import given, settings
from hypothesis import strategies as st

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
                    _job_entry(2, VERIFIER_NAME, 2, "2026-01-01T00:10:00Z"),
                    # The attempt endpoint echoes the boundary job it skipped,
                    # carrying the requested attempt and the original start.
                    _job_entry(1, BOUNDARY_NAME, 2, "2026-01-01T00:00:00Z"),
                ]
            },
            2,
            1,
            id="verifier-only-rerun-selects-the-echoed-real-execution",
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
                    _job_entry(1, BOUNDARY_NAME, 5, "2026-01-01T00:00:00Z"),
                    _job_entry(2, BOUNDARY_NAME, 6, "2026-01-01T00:00:00Z"),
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

# --- generated listings ------------------------------------------------------

#: Timestamps a generated listing draws from, deliberately coarse so ties and
#: orderings recur.
TIMESTAMPS = st.sampled_from(
    [
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:01Z",
        "2026-01-01T00:00:02Z",
        "2026-01-01T00:00:03Z",
    ]
)

#: Names a generated listing draws from, including the wanted one.
NAMES = st.sampled_from([BOUNDARY_NAME, VERIFIER_NAME, "Some other job"])

JOB_STRATEGY = st.builds(
    _job_entry,
    st.integers(min_value=1, max_value=10_000),
    NAMES,
    st.integers(min_value=1, max_value=2),
    TIMESTAMPS,
)


@st.composite
def listings(draw: st.DrawFn) -> list[Job]:
    """Draw a listing of jobs with repeated names, timestamps and attempts."""
    return draw(st.lists(JOB_STRATEGY, max_size=8))


def _boundary_jobs(listing: object) -> list[Job]:
    """Return every generated boundary job, in listing order."""
    pages = listing if isinstance(listing, list) else [listing]
    return [
        job
        for page in pages
        for job in page.get("jobs", [])
        if job["name"] == BOUNDARY_NAME
    ]


@settings(max_examples=200, deadline=None)
@given(listings(), st.sampled_from(["1", "2"]))
def test_the_selected_job_always_has_the_requested_name(
    jobs: list[Job], attempt: str
) -> None:
    """Whatever the listing, a selection is a boundary job or nothing."""
    listing = {"jobs": jobs}
    selected = selector.selected_job(listing, BOUNDARY_NAME, attempt)
    if selected is not None:
        assert selected["name"] == BOUNDARY_NAME, selected


@settings(max_examples=200, deadline=None)
@given(listings(), st.sampled_from(["1", "2"]))
def test_the_selection_refuses_ambiguity(jobs: list[Job], attempt: str) -> None:
    """Two executions in the requested attempt, or an unbreakable tie, is None."""
    listing = {"jobs": jobs}
    boundary = _boundary_jobs(listing)
    in_attempt = [job for job in boundary if str(job["run_attempt"]) == attempt]
    selected = selector.selected_job(listing, BOUNDARY_NAME, attempt)
    if len(in_attempt) > 1:
        assert selected is None, "two executions in one attempt must be refused"

    if not boundary:
        assert selected is None, "no boundary job must be refused"


def _expected(boundary: list[Job], attempt: str) -> int | None:
    """Return the id the rule selects, or None when it refuses the listing."""
    if not boundary:
        return None
    in_attempt = [job for job in boundary if str(job["run_attempt"]) == attempt]
    if len(in_attempt) > 1:
        return None
    if in_attempt:
        return in_attempt[0]["id"]
    earliest = min(job["started_at"] for job in boundary)
    ties = [job for job in boundary if job["started_at"] == earliest]
    if len(ties) > 1:
        return None
    return ties[0]["id"]


@settings(max_examples=300, deadline=None)
@given(listings(), st.sampled_from(["1", "2"]))
def test_the_rule_holds_over_generated_listings(
    jobs: list[Job], attempt: str
) -> None:
    """The selection matches the documented rule for every generated listing."""
    listing = {"jobs": jobs}
    boundary = _boundary_jobs(listing)
    selected = selector.selected_job(listing, BOUNDARY_NAME, attempt)
    expected = _expected(boundary, attempt)
    actual = None if selected is None else selected["id"]
    assert actual == expected, (actual, expected, boundary, attempt)


@settings(max_examples=200, deadline=None)
@given(listings())
def test_splitting_the_pages_does_not_change_the_selection(jobs: list[Job]) -> None:
    """The same jobs split across pages select the same execution."""
    merged = selector.selected_job({"jobs": jobs}, BOUNDARY_NAME, "1")
    split = selector.selected_job([{"jobs": jobs[:3]}, {"jobs": jobs[3:]}], BOUNDARY_NAME, "1")
    assert (merged is None) == (split is None), (merged, split)
    if merged is not None and split is not None:
        assert merged["id"] == split["id"], (merged, split)


@pytest.mark.parametrize(
    ("listed", "attempt", "expected"),
    [
        pytest.param(
            [
                _job_entry(1, BOUNDARY_NAME, 3, "2026-01-01T00:00:00Z"),
                _job_entry(2, BOUNDARY_NAME, 2, "2026-01-01T00:00:00Z"),
            ],
            "2",
            2,
            id="the-entry-in-the-requested-attempt-wins-despite-an-earlier-start",
        ),
        pytest.param(
            [
                _job_entry(1, BOUNDARY_NAME, 5, "2026-01-01T00:00:00Z"),
                _job_entry(2, BOUNDARY_NAME, 6, "2026-01-01T00:00:00Z"),
            ],
            "2",
            None,
            id="neither-is-in-attempt",
        ),
    ],
)
def test_an_equal_start_prefers_the_requested_attempt(
    listed: list[Job], attempt: str, expected: int | None
) -> None:
    """A tie is broken by the requested attempt, and refused when absent."""
    selected = selector.selected_job({"jobs": listed}, BOUNDARY_NAME, attempt)
    assert (None if selected is None else selected["id"]) == expected, selected
