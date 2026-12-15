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

    The attempt-scoped listing echoes a skipped job at every attempt, stamped
    with the start time of the execution that really ran, so among the jobs
    named *name* the earliest start is the real execution and the later ones
    are placeholders. A single job carrying *attempt* is accepted on its own,
    since it can only be the execution that ran in that attempt.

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
    named.sort(key=lambda job: str(job.get(STARTED_AT, "")))
    earliest = named[0]
    tie = len(named) > 1 and named[1].get(STARTED_AT) == earliest.get(STARTED_AT)
    return None if tie and not ran else earliest


def main(argv: typ.Sequence[str] | None = None) -> int:
    """Print the selected job's id, or fail naming the problem.

    Parameters
    ----------
    argv
        The arguments, defaulting to ``sys.argv[1:]``: the listing path, the
        job name and the attempt the listing was read for.

    Returns
    -------
    int
        Zero when a job was selected.

    Raises
    ------
    SystemExit
        If the arguments are wrong, the listing cannot be read or parsed, or
        no single execution can be selected.
    """
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) != 3:
        raise SystemExit(
            "usage: select_boundary_job.py LISTING_JSON JOB_NAME ATTEMPT"
        )
    path, name, attempt = args
    try:
        listing = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise SystemExit(f"cannot read the jobs listing at {path}: {exc}") from exc
    job = selected_job(listing, name, attempt)
    if job is None:
        raise SystemExit(f"no single {name!r} execution in the jobs listing")
    print(job[JOB_ID])
    return 0


if __name__ == "__main__":
    sys.exit(main())