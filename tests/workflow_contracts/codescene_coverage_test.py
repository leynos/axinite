"""Contract tests for the isolated pull-request coverage ratchet workflow.

Axinite's main coverage workflow retains its PostgreSQL matrix, E2E coverage,
Codecov uploads, and aggregate gate, and it is the one CodeScene publisher.
The pull-request workflow deliberately isolates the libsql-only report path,
and ratchets it against the baseline that workflow writes, so the unrelated
main-only legs cannot block it. It never contacts CodeScene; that half of the
rule is the shared CV-005 library's.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import re
from pathlib import Path

import yaml
from _workflow_policy import Job

SHA_RE: re.Pattern[str] = re.compile(r"[0-9a-f]{40}")

WORKFLOW_PATH = (
    Path(__file__).resolve().parents[2]
    / ".github"
    / "workflows"
    / "codescene-coverage.yml"
)


def _load() -> dict[str, object]:
    """Parse the CodeScene coverage workflow."""
    workflow = yaml.safe_load(WORKFLOW_PATH.read_text(encoding="utf-8"))
    assert isinstance(workflow, dict), "the workflow must parse as a mapping"
    return workflow


def _job(workflow: dict[str, object]) -> dict[str, object]:
    """Return the isolated coverage job."""
    jobs = workflow.get("jobs")
    assert isinstance(jobs, dict), "the workflow must declare a jobs mapping"
    job = jobs.get("coverage-check")
    assert isinstance(job, dict), "the workflow must declare coverage-check"
    return job


def _steps(job: dict[str, object]) -> list[dict[str, object]]:
    """Return the coverage job's ordered step mappings."""
    steps = job.get("steps")
    assert isinstance(steps, list), "coverage-check must declare steps"
    assert all(isinstance(step, dict) for step in steps), (
        "every coverage-check step must be a mapping"
    )
    return [step for step in steps if isinstance(step, dict)]


def _collapse(value: object) -> str:
    """Collapse a folded YAML condition to a single spaced line."""
    return " ".join(str(value).split())


def _find_step(job: dict[str, object], name: str) -> dict[str, object]:
    """Return a named coverage step."""
    matches = [step for step in _steps(job) if step.get("name") == name]
    assert len(matches) == 1, f"expected exactly one {name!r} step"
    return matches[0]


def _identity(step: dict[str, object]) -> str:
    """Name a step by its declared name, or by the action it invokes.

    The action's ref is deliberately dropped: Dependabot owns the version, and
    keying the ordering contract to one release would turn every bump into a
    manual edit. What must stay in place is which step runs where, not which
    release of an action runs there.
    """
    name = step.get("name")
    if isinstance(name, str) and name:
        return name
    uses = step.get("uses")
    assert isinstance(uses, str), (
        f"a step must declare a name or use an action, got {step!r}"
    )
    return uses.split("@", 1)[0]


def test_trigger_permissions_and_job_are_pr_only_and_isolated() -> None:
    """The workflow runs one least-privilege job for PRs to main."""
    workflow = _load()
    # No `workflow_dispatch`: the CV-005 library allows the lane only the
    # pull-request guard, and a declared guard is an AND term, so an OR with a
    # dispatch cannot be declared. A manual warm-cache run of the same
    # selection is a dispatch of `coverage.yml`.
    assert workflow.get("on") == {
        "pull_request": {"branches": ["main"]},
    }, "the CodeScene workflow must trigger for pull requests to main, and for nothing else"
    assert workflow.get("permissions") == {"contents": "read"}, (
        "the CodeScene workflow must grant only read access to contents"
    )

    jobs = workflow.get("jobs")
    assert isinstance(jobs, dict), "the workflow must declare a jobs mapping"
    assert set(jobs) == {"compile-contracts", "coverage-check"}, (
        "the workflow must contain the isolated coverage check and its "
        "required compile-contract job"
    )

    job = _job(workflow)
    assert _collapse(job.get("if")) == "github.event_name == 'pull_request'", (
        "coverage-check must run only for a pull request"
    )
    assert job.get("name") == "Coverage Ratchet", (
        "the job's check name must say what it does now: it ratchets, and it "
        "no longer checks anything with CodeScene"
    )
    # Read the arm a branch pull request selects rather than the raw scalar:
    # the value is a chain since the fork fallback, and a string comparison
    # would report the shape as wrong while the lane still buys it.
    selected = Job("codescene-coverage.yml", "coverage-check", job).labels_for_event(
        "pull_request"
    )
    assert selected == ("ubicloud-standard-4",), (
        "coverage-check is off the critical path, so it takes the cheaper "
        "shape: 683 s at half the rate beats 455 s at full"
    )
    assert {"strategy", "services"}.isdisjoint(job), (
        "coverage-check must not inherit the main matrix or PostgreSQL service"
    )
    assert job.get("needs") == ["compile-contracts"], (
        "coverage-check must wait for the uninstrumented compile-contract job"
    )
    assert all(
        not str(step.get("uses", "")).startswith("codecov/") for step in _steps(job)
    ), "the isolated CodeScene job must not request Codecov OIDC uploads"


def test_setup_and_generator_match_proven_libsql_coverage() -> None:
    """The isolated job copies the proven libsql-only setup and generator."""
    job = _job(_load())
    steps = _steps(job)
    identities = [_identity(step) for step in steps]
    assert identities == [
        "Free disk space",
        "actions/checkout",
        "Start resource sampler",
        "Install clang",
        "Setup Rust",
        "Install build tools",
        "Restore Cargo registry and index",
        "Install cargo-binstall",
        "Install cargo-component",
        "Probe Cargo tooling",
        "Build GitHub WASM tool (for metadata/schema tests)",
        "Build WASM channels (for integration tests)",
        "Generate coverage",
        "Report sccache statistics",
        "Report resource peaks",
    ], "coverage-check setup and report steps must stay ordered"

    # The toolchain, its llvm-tools component and the WASM target come from
    # `rust-toolchain.toml` through setup-rust, which is given no `toolchain`.
    setup = next(step for step in steps if step.get("name") == "Setup Rust")
    assert "toolchain" not in setup.get("with", {}), (
        "coverage-check must take its toolchain from rust-toolchain.toml"
    )

    # The registry cache carries no compiler output. sccache owns that from
    # the migration wave onwards; a target archive here would be a second
    # owner of the same state. The generic cache-ownership and tool-install
    # contracts in workflow_policy_test.py cover the key and pin shapes.
    cache = _find_step(job, "Restore Cargo registry and index")
    cache_with = cache.get("with")
    assert isinstance(cache_with, dict), "the cache step must declare inputs"
    assert "target" not in str(cache_with.get("path", "")), (
        "coverage-check must not archive a target tree"
    )
    # cargo-llvm-cov comes from generate-coverage, which installs its own
    # pinned, checksum-verified release. The dedicated compile-contract job
    # installs the same pinned nextest version through the workflow contract.
    binstall = _find_step(job, "Install cargo-binstall")
    assert str(binstall.get("uses", "")).startswith(
        "leynos/shared-actions/.github/actions/install-binstall@"
    ), "cargo-binstall must come from the shared checksum-verified action"
    # cargo-component has no install-action manifest, so it comes from
    # cargo-binstall with fail-closed strategies and a pinned version.
    component_step = _find_step(job, "Install cargo-component")
    component = str(component_step.get("run", ""))
    assert "--strategies crate-meta-data,quick-install" in component, (
        "cargo-component must be installed with fail-closed binstall strategies"
    )
    assert "cargo-component@$CARGO_COMPONENT_PIN" in component, (
        "cargo-component must carry a version pin; strategies alone stop a "
        "source build but not version drift"
    )
    assert "${{" not in component, (
        "the installer must read the pin from the step environment; a "
        "${{ }} expression is substituted into the script before the shell "
        "sees it, which is the shape that makes a run: body injectable"
    )
    pin = (component_step.get("env") or {}).get("CARGO_COMPONENT_PIN")
    assert pin == "${{ env.CARGO_COMPONENT_VERSION }}", (
        "the pin must come from the job's CARGO_COMPONENT_VERSION, so one "
        "edit moves every installer in the workflow"
    )
    # The alias only means something if the job actually defines the version.
    job_env = job.get("env")
    assert isinstance(job_env, dict), "coverage-check must declare a job env"
    declared_version = job_env.get("CARGO_COMPONENT_VERSION")
    assert isinstance(declared_version, str) and declared_version.strip(), (
        "coverage-check must define a non-empty CARGO_COMPONENT_VERSION; "
        "without it the step-local alias resolves to nothing and the "
        "installer silently loses its version pin"
    )
    assert (
        _find_step(job, "Build GitHub WASM tool (for metadata/schema tests)").get("run")
        == "make build-github-tool-wasm"
    ), "coverage-check must build the GitHub WASM fixture"
    assert (
        _find_step(job, "Build WASM channels (for integration tests)").get("run")
        == "./scripts/build-wasm-extensions.sh --channels"
    ), "coverage-check must build the WASM channel fixtures"

    generator = _find_step(job, "Generate coverage")
    # The compile-contract job runs the same selection under `ci`; coverage
    # uses a profile that excludes those fixture compilations.
    # `RUSTFLAGS` is empty on purpose: it displaces the development standard's
    # rustflags tables, which coverage must not take.
    # `build_standard_workflows_test.py` holds that exclusion.
    assert generator.get("env") == {
        "NEXTEST_PROFILE": "coverage",
        "RUSTFLAGS": "",
    }, (
        "coverage-check must use the filtered coverage profile after the "
        f"separate compile-contract run; its env is {generator.get('env')}"
    )
    # The selection (features, defaults, nextest, format, output path,
    # ratchet, no artefact) is the CV-005 library's: `.github/cv005.toml` names
    # it and the library compares it with the publisher. What stays here is
    # repository policy the library does not know.
    inputs = generator.get("with")
    assert isinstance(inputs, dict), "the generator must declare its inputs"
    assert inputs.get("cargo-wait-timeout") == "4200", (
        "the cargo watchdog is the third timeout tier that "
        "timeout_ordering_test.py orders; the action's default would kill a "
        "legal run"
    )
    assert inputs.get("cache-provider") == "external", (
        "the registry and compiler caches belong to their existing owners"
    )


def test_every_checkout_uses_the_same_ref() -> None:
    """Hold the workflow's checkout invocations to one ref.

    The ref belongs to Dependabot. Agreement is the contract: a partial bump
    would run the compile-contract job and the coverage job on different
    revisions of the same action under a single workflow.
    """
    jobs = _load().get("jobs")
    assert isinstance(jobs, dict), "the workflow must declare a jobs mapping"
    refs = {
        str(step["uses"]).split("@", 1)[1]
        for job in jobs.values()
        if isinstance(job, dict)
        for step in _steps(job)
        if str(step.get("uses", "")).startswith("actions/checkout@")
    }
    assert len(refs) == 1, (
        f"every checkout must use the same ref; the workflow declares {sorted(refs)}"
    )
