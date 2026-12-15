#!/usr/bin/env python3
"""Select the boundary job's real execution from an attempt-scoped listing.

A verifier-only re-run increments the verifier's attempt while the boundary
job keeps the attempt it already succeeded in. The run-level jobs endpoint
reports only each job's latest attempt, so the verifier reads the
attempt-scoped listing instead. That listing echoes a skipped job at every
attempt, stamped with the original start time, so the execution that actually
ran is the one with the earliest start among the jobs of the wanted name.

The selection is a pure function over the parsed listing so the contract suite
can prove it picks the real execution, refuses a placeholder-only listing and
refuses an ambiguous one.
"""

from __future__ import annotations

import json
import sys
import typing as typ
from collections import abc
from pathlib import Path

#: The fields the selection reads from each job in the listing.
STARTED_AT = "started_at"
JOB_ID = "id"
JOB_NAME = "name"

#: The Actions API path a job's log is downloaded from.
LOG_PATH = "/actions/jobs/{job_id}/logs"


def log_url(repository: str, job_id: str) -> str:
    """Return the API path a job's log is downloaded from.

    Parameters
    ----------
    repository
        The ``owner/name`` repository the run belongs to.
    job_id
        The selected job's id.

    Returns
    -------
    str
        The path for ``gh api``, rooted at the repository.
    """
    return f"repos/{repository}" + LOG_PATH.format(job_id=job_id)


def _jobs(listing: object) -> list[dict[str, typ.Any]]:
    """Return every job in a listing that may span several API pages.

    Parameters
    ----------
    listing
        The parsed response. It is either one page, with a ``jobs`` list, or
        the list of pages ``gh api --paginate`` concatenates into one array.

    Returns
    -------
    list of dict
        The job mappings, in page order.
    """
    pages = listing if isinstance(listing, list) else [listing]
    return [
        job
        for page in pages
        if isinstance(page, dict)
        for job in page.get("jobs", [])
        if isinstance(job, dict)
    ]


def selected_job(
    listing: object, name: str, attempt: str
) -> dict[str, typ.Any] | None:
    """Return the named job's execution in *listing* for *attempt*.

    A single entry carrying *attempt* is the execution this listing was read
    for, so it is selected. When none carries it, the listing echoes an
    earlier execution instead, and the earliest start is that execution. Two
    entries in the requested attempt, or a tie between earlier ones, cannot
    be told apart and are refused.

    Parameters
    ----------
    listing
        The parsed attempt-scoped response, or its list of pages.
    name
        The job name to select.
    attempt
        The attempt the listing was read for.

    Returns
    -------
    dict or None
        The execution that ran, or None when the listing holds no such job or
        no execution to prefer.
    """
    named = [job for job in _jobs(listing) if job.get(JOB_NAME) == name]
    if not named:
        return None
    ran = [job for job in named if str(job.get("run_attempt")) == attempt]
    if len(ran) > 1:
        return None
    if ran:
        # Exactly one entry carries the requested attempt, so it is the
        # execution this listing was read for.
        return ran[0]
    named.sort(key=lambda job: str(job.get(STARTED_AT, "")))
    earliest = named[0]
    tie = len(named) > 1 and named[1].get(STARTED_AT) == earliest.get(STARTED_AT)
    if tie:
        return None
    return earliest


def _read_listing(path: str) -> object:
    """Return the parsed listing at *path*.

    Parameters
    ----------
    path
        The file written by ``gh api --paginate --slurp``.

    Returns
    -------
    object
        The parsed document: one page or an array of pages.

    Raises
    ------
    SystemExit
        If the file cannot be read or parsed.
    """
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise SystemExit(f"cannot read the jobs listing at {path}: {exc}") from exc


def _select(args: list[str]) -> int:
    """Print the selected job's id for ``LISTING_JSON JOB_NAME ATTEMPT``.

    Parameters
    ----------
    args
        The three arguments for the selection form.

    Returns
    -------
    int
        Zero when an id was printed.

    Raises
    ------
    SystemExit
        If the listing holds no single execution of the named job.
    """
    path, name, attempt = args
    listing = _read_listing(path)
    if not isinstance(listing, (dict, list)):
        raise SystemExit(f"the jobs listing at {path} is not an object or array")
    job = selected_job(listing, name, attempt)
    if job is None:
        raise SystemExit(f"no single {name!r} execution in the jobs listing")
    print(job[JOB_ID])
    return 0


def main(argv: typ.Sequence[str] | None = None) -> int:
    """Print the selected job's id or the log path, or fail naming the problem.

    Parameters
    ----------
    argv
        The arguments, defaulting to ``sys.argv[1:]``. Either
        ``--log-path REPOSITORY JOB_ID``, which prints the log path, or
        ``LISTING_JSON JOB_NAME ATTEMPT``, which prints the selected id.

    Returns
    -------
    int
        Zero when the requested value was printed.

    Raises
    ------
    SystemExit
        If the arguments are wrong, the listing cannot be read or parsed, or
        no single execution can be selected.
    """
    args = list(sys.argv[1:] if argv is None else argv)
    if args[:1] == ["--log-path"]:
        if len(args) != 3:
            raise SystemExit("usage: select_boundary_job.py --log-path REPO JOB_ID")
        print(log_url(args[1], args[2]))
        return 0
    if len(args) != 3:
        raise SystemExit(
            "usage: select_boundary_job.py LISTING_JSON JOB_NAME ATTEMPT"
        )
    return _select(args)


if __name__ == "__main__":
    sys.exit(main())