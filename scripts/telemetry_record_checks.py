"""Pure checks over one CI telemetry record and its collector-visible marker.

The boundary workflow runs the pinned telemetry actions in one job and reads
their output in a second, because a step cannot read another step's log. This
module holds the checks both jobs make, as functions over parsed data, so the
regression tests in ``tests/workflow_contracts/ci_telemetry_boundary_test.py``
can hand them a missing marker, a duplicate marker or an incomplete sccache
shape and see each one refused.

The record's ``sha`` is the ``GITHUB_SHA`` of the run. On a ``pull_request``
event that is the synthetic merge commit, not the branch head, so the expected
identity comes from the job's own environment rather than from the PR head.
"""

from __future__ import annotations

import json
import typing as typ
from collections import abc

SCHEMA = 1
EVENT = "ci_runner_telemetry"
SAMPLER = "proc-stat"
MARKER = "DF12_CI_TELEMETRY "

#: Record field to the GitHub variable it must echo.
IDENTITY: dict[str, str] = {
    "repository": "GITHUB_REPOSITORY",
    "workflow": "GITHUB_WORKFLOW",
    "job": "GITHUB_JOB",
    "run_id": "GITHUB_RUN_ID",
    "attempt": "GITHUB_RUN_ATTEMPT",
    "sha": "GITHUB_SHA",
}

#: Fields every record carries, whatever the sampler and cache state.
RECORD_FIELDS: tuple[str, ...] = (
    "schema",
    "event",
    "sampler",
    "repository",
    "workflow",
    "job",
    "run_id",
    "attempt",
    "sha",
    "nproc",
    "clk_tck",
    "interval_seconds",
    "sample_count",
    "wall_seconds",
    "cpu_busy_cores_avg",
    "cpu_busy_cores_p95",
    "cpu_busy_cores_max",
    "cpu_core_seconds",
    "cpu_efficiency",
    "cpu_saturation_fraction",
    "cpu_steal_fraction",
    "peak_memory_mib",
    "mem_total_mib",
    "min_free_disk_mib",
)

#: Every sccache field the finish action documents. They are all present in
#: every record; only ``sccache_status`` is non-null when no cache ran.
SCCACHE_FIELDS: tuple[str, ...] = (
    "sccache_status",
    "sccache_stats_source",
    "sccache_stats_problem",
    "sccache_version",
    "sccache_cache_location_kind",
    "sccache_compile_requests",
    "sccache_hits",
    "sccache_misses",
    "sccache_hit_ratio",
    "sccache_cacheable_ratio",
    "sccache_read_errors",
    "sccache_write_errors",
    "sccache_timeouts",
    "sccache_non_cacheable",
    "sccache_requests_not_cacheable",
    "sccache_raw",
)


def required(name: str, environ: abc.Mapping[str, str]) -> str:
    """Return a required variable from *environ*, or fail naming it.

    Parameters
    ----------
    name
        The environment variable to read.
    environ
        The mapping to read it from. The scripts pass ``os.environ``; tests
        pass a mapping of their own.

    Returns
    -------
    str
        The variable's non-empty value.

    Raises
    ------
    SystemExit
        If the variable is absent or empty.
    """
    value = environ.get(name, "")
    if not value:
        raise SystemExit(f"{name} is empty; the caller did not publish it")
    return value


def is_number(value: object, *, integer: bool = False) -> bool:
    """Report whether *value* is a real number.

    Parameters
    ----------
    value
        The value to inspect.
    integer
        Restrict the answer to integer counters, so a float is refused.

    Returns
    -------
    bool
        True for an accepted number, and False for a bool, which subclasses
        int.
    """
    if isinstance(value, bool):
        return False
    if integer:
        return isinstance(value, int)
    return isinstance(value, (int, float))


def missing_fields(
    record: abc.Mapping[str, object], fields: abc.Iterable[str]
) -> list[str]:
    """Return the names of *fields* the record does not carry at all.

    Parameters
    ----------
    record
        The parsed record to inspect.
    fields
        The field names that must be present.

    Returns
    -------
    list of str
        The absent names, in the order given.
    """
    return [field for field in fields if field not in record]


def identity_problems(
    record: abc.Mapping[str, object], expected: abc.Mapping[str, str]
) -> list[str]:
    """Return every identity field that does not echo its expected value.

    Parameters
    ----------
    record
        The parsed record to inspect.
    expected
        Record field to the exact value it must echo.

    Returns
    -------
    list of str
        One message per mismatch; empty when every field matches.
    """
    return [
        f"{field} is {record.get(field)!r}, expected {value!r}"
        for field, value in expected.items()
        if str(record.get(field)) != value
    ]


def bounds_problems(record: abc.Mapping[str, object]) -> list[str]:
    """Return every problem with the processor count and free-disk mark.

    Parameters
    ----------
    record
        The parsed record whose ``nproc`` and ``min_free_disk_mib`` are
        checked.

    Returns
    -------
    list of str
        One message per bound the record does not meet.
    """
    problems: list[str] = []
    count = record.get("nproc")
    if not (is_number(count, integer=True) and count >= 1):
        problems.append(f"nproc is {count!r}")
    disk = record.get("min_free_disk_mib")
    if not (is_number(disk) and disk > 0):
        problems.append(f"min_free_disk_mib is {disk!r}")
    return problems


def sample_problems(record: abc.Mapping[str, object]) -> list[str]:
    """Return every problem with the sampling span.

    Parameters
    ----------
    record
        The parsed record to inspect.

    Returns
    -------
    list of str
        One message per invalid ``sample_count`` or ``interval_seconds``.
    """
    problems: list[str] = []
    count = record.get("sample_count")
    if not (is_number(count, integer=True) and count >= 2):
        problems.append(
            f"sample_count is {count!r}; the sampler did not take the two "
            "samples an interval needs"
        )
    interval = record.get("interval_seconds")
    if not (is_number(interval, integer=True) and interval >= 1):
        problems.append(f"interval_seconds is {interval!r}")
    return problems


def cpu_problems(record: abc.Mapping[str, object]) -> list[str]:
    """Return every problem with the sampled CPU values.

    Parameters
    ----------
    record
        The parsed record to inspect.

    Returns
    -------
    list of str
        One message per CPU or memory field that is not a number.
    """
    return [
        f"{field} is {record.get(field)!r}"
        for field in ("cpu_busy_cores_avg", "cpu_core_seconds", "peak_memory_mib")
        if not is_number(record.get(field))
    ]


def measurement_problems(record: abc.Mapping[str, object]) -> list[str]:
    """Return every problem with the sampled machine's shape and values.

    Parameters
    ----------
    record
        The parsed record to inspect.

    Returns
    -------
    list of str
        Every problem the individual measurement checks report.
    """
    return [
        *bounds_problems(record),
        *sample_problems(record),
        *cpu_problems(record),
    ]


def absent_sccache_problems(record: abc.Mapping[str, object]) -> list[str]:
    """Return every problem with a job that ran without a cache.

    The action documents that a job with no sccache reports ``absent`` and
    null counts, never zeros, so that it cannot read as a healthy but idle
    cache. Every documented field must be present; ``record.get`` alone would
    let a field the action stopped emitting pass as null.

    Parameters
    ----------
    record
        The parsed record to inspect.

    Returns
    -------
    list of str
        One message per missing field, wrong status or non-null count.
    """
    problems = missing_fields(record, SCCACHE_FIELDS)
    if problems:
        return [f"the record lacks sccache fields: {sorted(problems)}"]
    if record.get("sccache_status") != "absent":
        problems.append(
            f"sccache_status is {record.get('sccache_status')!r}, expected "
            "'absent' on a job that installs no sccache"
        )
    for field in SCCACHE_FIELDS:
        if field != "sccache_status" and record.get(field) is not None:
            problems.append(
                f"{field} is {record.get(field)!r}; a job without sccache must "
                "report null, not a value or zero"
            )
    return problems


def telemetry_problems(
    record: abc.Mapping[str, object], expected: abc.Mapping[str, str]
) -> list[str]:
    """Return every problem with one parsed telemetry record.

    Parameters
    ----------
    record
        The parsed record to inspect.
    expected
        Record field to the exact identity value it must echo.

    Returns
    -------
    list of str
        Every schema, event, sampler, identity, measurement or sccache
        problem; empty when the record is sound.
    """
    missing = missing_fields(record, RECORD_FIELDS)
    problems = [f"the record lacks fields: {sorted(missing)}"] if missing else []
    if record.get("schema") != SCHEMA:
        problems.append(f"schema is {record.get('schema')!r}, expected {SCHEMA}")
    if record.get("event") != EVENT:
        problems.append(f"event is {record.get('event')!r}, expected {EVENT!r}")
    if record.get("sampler") != SAMPLER:
        problems.append(
            f"sampler is {record.get('sampler')!r}, expected {SAMPLER!r}"
        )
    problems.extend(identity_problems(record, expected))
    problems.extend(measurement_problems(record))
    problems.extend(absent_sccache_problems(record))
    return problems


def marker_payloads(log_text: str) -> tuple[list[dict[str, typ.Any]], list[str]]:
    """Return each marker line's JSON object, and every parse problem.

    Parameters
    ----------
    log_text
        The job log to scan.

    Returns
    -------
    tuple of (list of dict, list of str)
        The parsed records in line order, and one message per marker whose
        payload was not a JSON object.
    """
    payloads: list[dict[str, typ.Any]] = []
    problems: list[str] = []
    for line_number, line in enumerate(log_text.splitlines(), start=1):
        index = line.find(MARKER)
        if index < 0:
            continue
        payload = line[index + len(MARKER) :].strip()
        try:
            record = json.loads(payload)
        except ValueError:
            problems.append(f"line {line_number} carries a marker that is not JSON")
            continue
        if not isinstance(record, dict):
            problems.append(
                f"line {line_number} carries a marker that is not a JSON object"
            )
            continue
        payloads.append(record)
    return payloads, problems


def emitted_problems(
    log_text: str, expected: abc.Mapping[str, str]
) -> list[str]:
    """Return every problem with the record the collector would read.

    The finish action prints exactly one marker line, and a duplicated marker
    would give the collector two records for one job. A file-only check cannot
    see that, so the log the collector follows is parsed here.

    Parameters
    ----------
    log_text
        The completed job's log.
    expected
        Record field to the exact identity value it must echo.

    Returns
    -------
    list of str
        Every parse, count or record problem; empty for exactly one sound
        marker.
    """
    payloads, problems = marker_payloads(log_text)
    if problems:
        problems.append(
            "the marker line did not parse, so the collector would read no record"
        )
    elif len(payloads) != 1:
        problems.append(
            f"expected exactly one {MARKER.strip()} line; found {len(payloads)}"
        )
    else:
        problems.extend(telemetry_problems(payloads[0], expected))
    return problems


#: The step outcome each harness step must report.
EXPECTED_OUTCOMES: dict[str, str] = {
    "failure_outcome": "failure",
    "finish_outcome": "success",
    "sccache_outcome": "success",
}


def outcome_problems(outcomes: abc.Mapping[str, str]) -> list[str]:
    """Return every step outcome that is not the one the harness needs.

    Parameters
    ----------
    outcomes
        The harness step names to their reported outcomes.

    Returns
    -------
    list of str
        One message per wrong outcome.
    """
    return [
        f"{name} was {outcomes.get(name)!r}, expected {want!r}"
        for name, want in EXPECTED_OUTCOMES.items()
        if outcomes.get(name) != want
    ]


def sccache_report_problem(outcomes: abc.Mapping[str, str]) -> list[str]:
    """Return a problem when sccache-report did not stand down.

    Parameters
    ----------
    outcomes
        The harness step names to their reported outcomes.

    Returns
    -------
    list of str
        One message unless ``sccache_reported`` is ``"false"``.
    """
    reported = outcomes.get("sccache_reported")
    if reported != "false":
        return [f"sccache-report reported {reported!r}; no sccache is installed"]
    return []


def sampler_problem(outcomes: abc.Mapping[str, str]) -> list[str]:
    """Return a problem when finish did not classify the machine as sampled.

    Parameters
    ----------
    outcomes
        The harness step names to their reported outcomes.

    Returns
    -------
    list of str
        One message unless ``sampler_output`` is ``proc-stat``.
    """
    sampler = outcomes.get("sampler_output")
    if sampler != SAMPLER:
        return [
            f"the finish action's sampler output was {sampler!r}, "
            f"expected {SAMPLER!r}"
        ]
    return []


def failure_path_problems(outcomes: abc.Mapping[str, str]) -> list[str]:
    """Return every problem with the failure path the harness forced.

    Parameters
    ----------
    outcomes
        The harness step names to their reported outcomes.

    Returns
    -------
    list of str
        Every outcome, report and sampler problem.
    """
    return [
        *outcome_problems(outcomes),
        *sccache_report_problem(outcomes),
        *sampler_problem(outcomes),
    ]