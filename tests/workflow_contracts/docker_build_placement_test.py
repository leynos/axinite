"""Contracts for where `test.yml` `docker-build` runs, and what it checks first.

The job builds a local image and nothing downstream consumes it, so only a
developer waiting on a branch pull request justifies a paid runner. A push to
`main`, a schedule, a fork and a Dependabot pull request all run GitHub-hosted.

Moving a daemon-dependent job between runner pools is only safe when the job
says, before it builds, whether the daemon it needs is there. So the routing
contract travels with a preflight contract: the job checks the daemon and the
resources the build needs before `docker build`, and exports nothing a pull
request could come to depend on.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import typing as typ

import pytest
from _runs_on import EVENT_CONDITION_RE
from _workflow_files import jobs_of
from _workflow_policy import HOSTED_CONDITION, Job, conditional_runs_on_arms

if typ.TYPE_CHECKING:  # pragma: no cover - typing only
    from collections.abc import Callable

    from _estate import Estate

WORKFLOW = "test.yml"
JOB = "docker-build"
HOSTED = "ubuntu-latest"
PAID = "ubicloud-standard-4"

#: The step that must run before the build, by name, so the log shows it.
PREFLIGHT_STEP = "Docker daemon and privilege preflight"

#: What the preflight must ask the daemon. `docker info` fails when the daemon
#: is unreachable or the runner user may not use its socket, which are the two
#: faults a pool move can introduce.
PREFLIGHT_COMMAND = "docker info"

#: Text in a step that would make the image, or its layers, outlive the job.
#: A pull request could then come to depend on where `main` built it.
EXPORT_MARKERS: tuple[str, ...] = (
    "--cache-to",
    "--push",
    "--output",
    "docker push",
    "docker save",
    "actions/upload-artifact",
    "actions/cache",
    "docker/build-push-action",
)


class Context(typ.NamedTuple):
    """The parts of a run's context that the job's `runs-on` reads."""

    event: str
    is_fork: bool = False
    is_dependabot: bool = False


def _holds(condition: str | None, context: Context) -> bool:
    """Evaluate one `runs-on` arm's condition against a run's context."""
    if condition is None:
        return True
    event = EVENT_CONDITION_RE.match(condition)
    if event is not None:
        return event["event"] == context.event
    if condition == HOSTED_CONDITION:
        # Off a pull request, `github.event.pull_request` is empty, so both
        # halves of the hosted condition read as false.
        return context.event == "pull_request" and (
            context.is_fork or context.is_dependabot
        )
    pytest.fail(f"no evaluation is defined for the condition {condition!r}")


def resolve(declared: str, context: Context) -> str:
    """Return the label a chained `runs-on` selects in a context."""
    arms = conditional_runs_on_arms(declared)
    assert arms is not None, f"{declared!r} is not a chain the reader splits"
    return next(label for condition, label in arms if _holds(condition, context))


def _docker_build(estate: Estate) -> Job:
    """Return the `docker-build` job from the estate."""
    found = [job for job in jobs_of(WORKFLOW, estate[WORKFLOW]) if job.job_id == JOB]
    assert len(found) == 1, f"expected one {WORKFLOW}:{JOB}, found {len(found)}"
    return found[0]


def _runs_on(job: Job) -> str:
    """Return the job's `runs-on` scalar."""
    declared = job.body.get("runs-on")
    assert isinstance(declared, str), f"{job} must declare `runs-on` as a scalar"
    return declared


def _step_index(job: Job, predicate: Callable[[dict[str, object]], bool]) -> int:
    """Return the index of the only step matching a predicate."""
    matches = [index for index, step in enumerate(job.steps) if predicate(step)]
    assert len(matches) == 1, f"{job}: expected one matching step, got {matches}"
    return matches[0]


def _run(step: dict[str, object]) -> str:
    """Return a step's `run` script, empty when it has none."""
    script = step.get("run")
    return script if isinstance(script, str) else ""


ROUTES: tuple[tuple[Context, str], ...] = (
    (Context("schedule"), HOSTED),
    (Context("push"), HOSTED),
    (Context("pull_request", is_fork=True), HOSTED),
    (Context("pull_request", is_dependabot=True), HOSTED),
    (Context("pull_request"), PAID),
    (Context("workflow_dispatch"), PAID),
)


@pytest.mark.parametrize(
    ("context", "expected"),
    ROUTES,
    ids=[
        "schedule",
        "push",
        "fork-pull-request",
        "dependabot-pull-request",
        "branch-pull-request",
        "workflow-dispatch",
    ],
)
def test_docker_build_routes_by_context(
    estate: Estate, context: Context, expected: str
) -> None:
    """Only a branch pull request, or a dispatch, buys the paid runner.

    The push row is the one this contract was added for: a post-merge build
    has nobody waiting on it and exports nothing, so it runs GitHub-hosted.
    The branch pull request row holds the other side, so the move cannot
    quietly take the developer lane off Ubicloud as well.
    """
    declared = _runs_on(_docker_build(estate))
    assert resolve(declared, context) == expected, (
        f"{WORKFLOW}:{JOB} must run on {expected} for {context}; its `runs-on` "
        f"{declared!r} selects {resolve(declared, context)!r}"
    )


def test_the_preflight_runs_before_the_build(estate: Estate) -> None:
    """The daemon is checked, unconditionally, before anything is built.

    A preflight after the build, or one a condition can skip, would let a
    runner without a usable daemon fail inside `docker build` instead, where
    the cause is several hundred lines from the error.
    """
    job = _docker_build(estate)
    preflight = _step_index(job, lambda step: step.get("name") == PREFLIGHT_STEP)
    build = _step_index(job, lambda step: "docker build" in _run(step))
    step = job.steps[preflight]
    assert preflight < build, (
        f"{job}: {PREFLIGHT_STEP!r} is step {preflight} and the build is step "
        f"{build}; the preflight must come first"
    )
    assert PREFLIGHT_COMMAND in _run(step), (
        f"{job}: {PREFLIGHT_STEP!r} must ask the daemon with {PREFLIGHT_COMMAND!r}"
    )
    assert "if" not in step, f"{job}: {PREFLIGHT_STEP!r} must not be conditional"
    assert not step.get("continue-on-error"), (
        f"{job}: {PREFLIGHT_STEP!r} must fail the job when it fails"
    )


def test_docker_build_exports_nothing(estate: Estate) -> None:
    """The image stays on the runner, so its placement is invisible to a PR.

    This is what makes the hosted push lane safe: were the job to export a
    cache or an artefact, a pull request could read what `main` produced, and
    the pool that produced it would matter.
    """
    job = _docker_build(estate)
    exporting = [
        (index, marker)
        for index, step in enumerate(job.steps)
        for marker in EXPORT_MARKERS
        if marker in f"{step.get('uses', '')}\n{_run(step)}"
    ]
    assert not exporting, (
        f"{job} exports from steps {exporting}; review its placement before "
        "letting `main` build it on a different pool from pull requests"
    )


@pytest.mark.parametrize(
    ("declared", "context", "expected"),
    [
        pytest.param(
            f"${{{{ {HOSTED_CONDITION} && '{HOSTED}' || '{PAID}' }}}}",
            Context("push"),
            PAID,
            id="hosted-condition-is-false-off-a-pull-request",
        ),
        pytest.param(
            f"${{{{ github.event_name == 'push' && '{HOSTED}' || '{PAID}' }}}}",
            Context("push"),
            HOSTED,
            id="event-arm-selects",
        ),
    ],
)
def test_resolve_reads_each_arm(declared: str, context: Context, expected: str) -> None:
    """The evaluator answers each condition the job's chain uses."""
    assert resolve(declared, context) == expected


def test_resolve_refuses_an_unknown_condition() -> None:
    """An arm the evaluator cannot answer fails, rather than reading as false."""
    condition = "github.event.pull_request.head.repo.private"
    declared = f"${{{{ {condition} && '{HOSTED}' || '{PAID}' }}}}"
    with pytest.raises(pytest.fail.Exception):
        resolve(declared, Context("pull_request"))
