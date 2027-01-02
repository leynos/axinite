# Developer's Guide

This guide explains the local prerequisites for working on Axinite and
reproducing the build and test workflows on this branch.

For the current system architecture and subsystem boundaries, see
[`docs/axinite-architecture-overview.md`](axinite-architecture-overview.md).

Feature flags use authenticated `GET /api/features` and
`PUT /api/settings/feature_flag:<name>` endpoints. Their headers, persistence,
and error behaviour are documented in
[RFC 0009](rfcs/rfc-0009-feature-flags-frontend.md). The framework-independent
flag identifiers and resolution policy live in `src/feature_flags/`, while
gateway commands and queries live in
`src/channels/web/handlers/feature_registry/application.rs`. The HTTP header
and settings-store adapter is its sibling,
`src/channels/web/handlers/feature_registry.rs`. See the
[boundary map](axinite-architecture-overview.md#46-dependency-and-boundary-map)
for the current subsystem boundaries.

Flag queries and their storage adapter emit no telemetry. HTTP delivery records
read observations; explicit override commands record admission wait and total
latency. With the `metrics` feature enabled, histograms include
`axinite.feature_flags.admission_wait_seconds` and
`axinite.feature_flags.command_latency_seconds`. Availability metrics use fixed
subsystem and surface labels. Tracing carries random request or operation IDs,
without exposing deployment identifiers, flag names, or database contents.

## 1. Purpose

The repository's development build standard is the default for every
development, test, lint and typecheck build: the `mold` linker, the parallel
`rustc` frontend, on a pinned nightly toolchain. The compile-time reduction
plan assumes local contributors can reproduce that setup before they measure
anything or change build defaults, and section 8 describes it, including the
builds that deliberately do not take it.

This guide documents the required and optional tools for common workflows so
contributors do not discover missing prerequisites halfway through a build.

## 2. Supported environments

The repository builds on Linux, macOS, Windows, and Windows Subsystem for Linux
(WSL). The fastest documented path is Linux or WSL, because `mold` ships for
Linux alone and the standard's linker setting is scoped to it. macOS and
Windows take the parallel frontend and the platform linker.

For compile-time or CI changes, prefer Linux or WSL so local results line up
with the current CI setup.

## 3. Required tools

Install these tools before running the standard repository commands:

1. `rustup`, which supplies the dated nightly pinned in `rust-toolchain.toml`
   with its components and the `wasm32-wasip2` target.
   `make install-build-tools` installs them, and `make check-build-tools`
   verifies them. Stable Rust `1.95` is the minimum supported version (MSRV),
   checked in CI alone; see "Toolchain policy" in section 8.
2. `clang` on Linux or WSL, the linker driver `.cargo/config.toml` names.
3. `mold` 2.41.0 on Linux or WSL, the release pinned in `tools/mold/VERSION`.
   `make install-build-tools` installs it into `~/.local`, verified against
   `tools/mold/SHA256SUMS`, and the Makefile puts `~/.local/bin` first on
   `PATH` so the pin wins over a distribution package.
4. `wasm-tools`.
5. `cargo-component`.
6. `cargo-nextest`.
7. `jq`.
8. `make`.
9. Git.
10. Node.js for `make test-workflow-contracts`; `mdtablefix` requires Node.js
    when the suite runs with its restricted `PATH`.
11. `uv` for the workflow-contract suite and the optional formal-verification
    targets.

The root crate declares `rust-version = "1.95"` in `Cargo.toml`, and every
workspace member declares the same. The repository also includes standalone
WebAssembly (WASM) tool and channel crates, so WASM tooling is required for
more than release-only workflows.

### Optional Kani and Verus proof tools

The proof tools are pinned for Linux x86-64 and remain outside ordinary Rust
builds. Install and run them explicitly with `make install-kani`, `make kani`,
`make install-verus`, `make install-z3`, and `make verus`. `make formal-pr`
runs the selected Kani and Verus proofs. `make test-prover-tools` exercises the
command boundaries and deliberate proof failures. These targets need network
access for first-time installation. The prover CLI runs under `uv` with Python
3.14; the integration test targets accept Python 3.12 or newer.

The pinned Z3 archive targets glibc 2.39 and is verified on glibc 2.39 hosts.
An older host may complete `make install-z3` but then fail when `make verus`
starts the solver, so use a glibc 2.39 host or newer for proof runs.

The initial Kani fixture and Verus model validate the toolchain and runner
contracts only. They do not establish properties of Axinite's runtime or the
Monty helper. See
[formal verification methods](formal-verification-methods-in-axinite.md) for
the demonstrated proof scope and future production-proof requirements.

The prover wrapper sets `CARGO_INCREMENTAL=0` for every child command. The
dedicated formal-verification workflow also sets it at job scope; ordinary
builds do not install or invoke Kani or Verus.

## 4. Extra tools for the compile-time reduction effort

Install these extra tools for work on the compile-time reduction plan:

1. `/usr/bin/time` or an equivalent timing tool.

`cargo-nextest` is now part of the standard local test path on this branch
because `make test` uses it for the root crate. The timing tool remains
specific to the compile-time reduction work.

## 5. CI build environment

CI jobs in this repository set `CARGO_INCREMENTAL="0"` at the job environment
level for the `test`, `coverage`, and `mutation-testing` workflows. Incremental
compilation writes per-crate fingerprint and dependency files into
`target/debug/incremental` and `target/debug/.fingerprint`. Those artefacts
grow quickly across builds and are rarely reused across cache boundaries in CI,
so disabling them keeps the action cache compact and prevents "No space left on
device" failures on hosted runners.

Disk space is also managed explicitly before each build with the
`jlumbroso/free-disk-space` action on GitHub-hosted runners only; Ubicloud
images have the room. That action removes large optional packages (Android SDK,
.NET, and Haskell toolchains) before the compile step begins. CI no longer trims
`target` before saving a cache, because CI no longer archives `target` at all;
see "Cache ownership" below.

The `gag` crate appears as a `[dev-dependencies]` entry in `Cargo.toml`. It
provides `gag::BufferRedirect::stdout()` to capture standard output in tests
that assert on printed startup or boot-screen content — for example, the
`print_startup_info_matches_snapshot` test in `src/startup/boot.rs`. The crate
is compiled only when running tests and has no effect on the production binary.

### Workflow pins and Dependabot

Dependabot owns the upgrade of GitHub Actions and reusable workflows, including
calls into `leynos/shared-actions`. Contract tests that assert a caller's exact
commit SHA create a lockstep dependency: every time Dependabot opens a bump PR,
the test fails until a human edits the pinned constant to match. That defeats
the purpose of automated dependency updates and turns a routine bump into a
manual chore.

Contract tests may still verify the *shape* of a reusable-workflow caller. They
must not verify the specific SHA value.

- Do assert the workflow references the correct reusable workflow path.
- Do assert the ref is pinned to a full 40-character commit SHA, not a
  mutable branch such as `main` or `rolling`.
- Do assert the expected `on:` triggers, least-privilege `permissions:`, and
  the inputs the caller relies on.
- Do not hard-code the current SHA value as an expected string. Match it with
  a pattern instead.
- Do not fail a test purely because Dependabot bumped the pinned SHA.

```python
import re

SHA_RE = re.compile(r"^[0-9a-f]{40}$")

def test_uses_pinned_full_sha(caller_step):
    ref = caller_step["uses"].split("@")[-1]
    assert SHA_RE.match(ref), f"expected a 40-hex commit SHA, got {ref!r}"
```

If a workflow's behaviour genuinely depends on a feature only present from a
particular commit onwards, express that as a comment or a changelog note, not
as a test assertion on the SHA string.

### Job classification and runner placement

Every CI job belongs to one of eleven classes, and the class decides the
runner. Ubicloud bills by the minute for a runner shape chosen to compile Rust,
so a job that only calls the GitHub API consumes an expensive shape for work a
free runner does equally well.

Two workflows serve both a developer event and a cron, so their runner depends
on the event. The table gives the developer runner, which is the one a
contributor sees; on `schedule` those jobs run on `ubuntu-latest` instead, and
`tests/workflow_contracts/scheduled_placement_test.py` fails if they stop doing
so. The affected rows are marked. Every row that a `pull_request` can dispatch
also falls back to `ubuntu-latest` for a pull request from a fork, which cannot
obtain an Ubicloud runner at all; see "The fork fallback" below. With the
`UBICLOUD_RUNNERS` variable set to `off`, every row runs GitHub-hosted.
`codescene-coverage.yml` `coverage-check` is not in the table: it always runs on
`ubuntu-latest`.

| Class                                  | Jobs                                                                                                                              | Runner                                                                                        |
| -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| Build and test                         | `coverage.yml` `coverage` (two matrix legs), `coverage.yml` `coverage-libsql`, `coverage.yml` `e2e-coverage`                      | `ubicloud-standard-4`                                                                         |
| Build and test, fork-dependent         | `code_style.yml` `clippy`                                                                                                         | `ubicloud-standard-4` on a branch pull request, `ubuntu-latest` on a fork's                   |
| Build and test, fork-dependent, small  | `code_style.yml` `format`                                                                                                         | `ubicloud-standard-2` on a branch pull request, `ubuntu-latest` on a fork's                   |
| Build and test, event-dependent        | `test.yml` `tests` (not on `push`), `test.yml` `wasm-wit-compat`                                                                  | `ubicloud-standard-4` on a developer event, `ubuntu-latest` on `schedule`                     |
| Build and test, event-dependent, small | `test.yml` `telegram-tests`, `test.yml` `github-tool-tests`                                                                       | `ubicloud-standard-2` on a developer event, `ubuntu-latest` on `schedule`                     |
| Build and test, event-dependent        | `e2e.yml` `build`                                                                                                                 | `ubicloud-standard-4` on a developer event, `ubuntu-latest` on `schedule`                     |
| Test only, event-dependent, small      | `e2e.yml` `test`                                                                                                                  | `ubicloud-standard-2` on a developer event, `ubuntu-latest` on `schedule`                     |
| Docker, event-dependent                | `test.yml` `docker-build`                                                                                                         | `ubicloud-standard-4` on a pull request or dispatch, `ubuntu-latest` on `push` and `schedule` |
| Windows                                | `code_style.yml` `clippy-windows`, `test.yml` `windows-build`                                                                     | `windows-latest`                                                                              |
| Release                                | `release-plz.yml` `release-plz-release`, `release-plz.yml` `release-plz-pr`                                                       | `ubuntu-latest`                                                                               |
| Label and classify, utility            | `pr-label-scope.yml` `scope`, `pr-label-classify.yml` `classify`                                                                  | `ubicloud-standard-2-arm`                                                                     |
| Roll-up and report                     | `code_style.yml` `code-style`, `test.yml` `run-tests`, `coverage.yml` `coverage-gate`, `e2e.yml` `e2e`                            | `ubuntu-latest`                                                                               |
| Metadata, utility, fork-dependent      | `regression-test-check.yml` `regression-test`                                                                                     | `ubicloud-standard-2-arm` on a branch pull request, `ubuntu-latest` on a fork's               |
| Scheduled and metadata                 | `audit.yml` `audit`, `test.yml` `audit`, `test.yml` `version-check`, `mutation-testing.yml` `tests`, `mutation-testing.yml` `e2e` | `ubuntu-latest`                                                                               |

The placement rule is therefore: a job may run on an Ubicloud runner only when
it compiles or executes the product, or when it is a short utility job that the
hosted pool makes wait. Everything else is GitHub-hosted. Windows lanes stay on
GitHub-hosted runners because Ubicloud publishes Linux images only.

The utility exception is the user's ruling of 25 September 2026, recorded in
[ADR 0013](adrs/adr-0013-place-ci-jobs-by-rule.md). Contention is the only
reason to move such a job, so each moved job carries its measured wait, and it
takes the smallest shape: `ubicloud-standard-2-arm` when it does not depend on
the CPU architecture, `ubicloud-standard-2` when it does. The two labelling
jobs and `regression-test` moved: on the hosted pool they took 4 to 20 seconds
to run and waited up to 1,495, 2,098 and 734 seconds to start. The scheduled
`audit.yml` `audit` waited one or two seconds, so it stays hosted.
`tests/workflow_contracts/_utility_jobs.py` names the moved jobs with their
measurements, and `runner_placement_test.py` requires each to hold its smallest
shape and to build nothing. They are exempt from the telemetry below, which
exists to decide a resize, because a job already on the smallest shape has none
to make. `regression-test` runs on `pull_request`, so it takes the fork
fallback; the labelling jobs run on `pull_request_target`, which runs in this
repository's context for a fork too. `classify` checks out the base branch,
never the fork's code, and `scope` checks out nothing, since `actions/labeler`
reads the changed paths through the API. Each utility job states its token's
`permissions` rather than inheriting the repository default, and no checkout in
one keeps its credentials; `runner_placement_test.py` asserts both.

`code_style.yml` `format` is the one deliberate exception, and the contract
encodes it by counting `cargo fmt` as qualifying. The job compiles nothing:
`cargo fmt`, `make spelling`, `make nixie`, and `make test-workflow-contracts`
are all analysis. It keeps a paid label because it needs the Rust toolchain and
sits on the developer feedback path, where it finishes in a median of about 175
seconds. It is not a precedent: no other non-compiling job qualifies, and
`format` is excluded from the sccache wiring for exactly the reason it is the
exception here. Its shape is decided under "Runner shape" below, where it is
the case that shows why wall time alone cannot choose one.

`tests/workflow_contracts/runner_placement_test.py` enforces the rule against
an allow-list of the jobs permitted on Ubicloud. Adding a job to that
allow-list is a deliberate decision that belongs in the same pull request as
the workflow change. Every Ubicloud job must also declare `timeout-minutes`, so
a hung job cannot bill indefinitely.

`test.yml` `docker-build` needs a Docker daemon, so it opens with a daemon and
privilege preflight that fails, with the cause named, before `docker build`
starts. The preflight checks that the runner user reaches the daemon's socket
without `sudo` (`docker info`), that the engine is Linux on x86_64, that it has
the 6,144 MiB the build needs above its measured 5,527 MiB peak, and that the
daemon's data root has 10 GiB free. The job builds a local image and exports no
cache, artefact or registry push, so nothing a pull request reads depends on
the pool that built it. A branch pull request, where a developer waits,
therefore keeps `ubicloud-standard-4`, as does a manual dispatch, like every
other event-dependent lane; a push to `main`, a schedule, a fork's pull request
and a Dependabot pull request run on `ubuntu-latest`.

`release.yml` is generated by dist, but it is not regenerated wholesale on a
version bump. Its build matrix keeps the cache wiring dist emits, runs only on
a tag push, and never uses an Ubicloud runner, so it sits outside these
contracts. The job runners are not written in the file:
`dist plan --output-format=json` computes them from
`[workspace.metadata.dist.github-custom-runners]` in the root `Cargo.toml`, and
both `release.yml` and `release-package-validation.yml` read that plan. When a
runner label changes, run the plan and check
`ci.github.artifacts_matrix.include`; every Apple target must appear with its
native architecture.

`allow-dirty = ["ci"]` exists because the tracked file carries hand-added jobs
and patches that dist does not emit, and replacing it with generator output
would delete them. The procedure for a generator change is to copy the tree to
a scratch worktree, remove the `allow-dirty` key there, run
`dist generate --mode ci`, and inspect the diff against the tracked workflow.
The only expected differences are the WASM gating, registry checksum patching,
`build-wasm-extensions`, the host-job WASM integration,
`update-registry-checksums`, the nightly and `RUSTFLAGS` handling, the en-GB
spelling edits, and the action version bumps. Preserve those hand-maintained
jobs and patches in the tracked file, and discard the scratch output.

#### Runner shape, and the telemetry that justifies it

Placement decides whether a job runs on a paid runner. Shape decides how much
that minute costs, and the two are separate decisions. Every Linux job used to
sit on `ubicloud-standard-8`, so the formatting gate, which compiles nothing,
cost the same per minute as the test matrix.

Jobs are sized individually against measurement:

| Shape                 | Carries                                          |
| --------------------- | ------------------------------------------------ |
| `ubicloud-standard-2` | Jobs whose peak memory and wall time both fit it |
| `ubicloud-standard-4` | Everything else that compiles                    |

`ubicloud-standard-8` is no longer bought. It was removed from
`.github/actionlint.yaml` and from `APPROVED_SHAPES` when `e2e.yml` left it, so
a job written against it now fails actionlint and the sizing contract rather
than quietly costing four times the rate.

The acceptance rule has two arms, because wall time and cost pull in opposite
directions and only one of them is felt by a person waiting:

- **A job on the critical path** takes a smaller shape when warm wall time stays
  within 1.5x. The critical path is whichever job finishes last, currently
  `Tests (default)`.
- **A job off the critical path** takes the cheaper shape whenever its memory
  peak stays under 60% of that shape. Halving the shape halves the rate, so
  anything short of doubling the wall time is a saving, and nobody waits on it.

Both arms need the sampled peak to leave room for a cold run, which compiles
everything and so costs more than the warm run being measured.

The first measurement moved three jobs, and each is recorded in the table with
the number that decided it. `docker-build` at 1.60x and `coverage-check` at
1.50x are off the critical path and stay on the cheaper shape, at 35% and 46%
of memory. `format` first went the other way: it reached 6,741 MiB of its 7,940
MiB rendering Mermaid through a headless browser, so it sat on `standard-4`.
Mermaid now renders through `merman-cli`, and the removed
`scripts/ci-resource-sampler.sh` measured a 1,894 MiB peak on `standard-2`
itself (run 47458935721; 4,040 MiB on a later run, still 51% of the shape), so
`format` moved to `standard-2` on 4 December 2026. The minimum supported Rust
version (MSRV) check, `msrv`, moved the same day, at a 4,029 MiB peak (run
47093301625), and peaked at 3,929 MiB on its first run on the shape, because it
is off the critical path and under 60% of the shape. Those peaks were warm:
every Rust compile was a cache hit. A cold run compiles more, so if `msrv` is
ever killed for memory, the telemetry record's peak memory is the evidence to
move it back to `standard-4`.

`tests/workflow_contracts/runner_sizing_test.py` holds the assignment as an
explicit table, job by job, with the reason and the wall time it was decided
against. A structural rule cannot make this call: `cargo fmt` needs the
toolchain but compiles nothing, and `telegram-tests` compiles a small
out-of-workspace crate in 33 seconds, so any predicate keyed on "does it invoke
the compiler" sizes both wrongly. Changing a shape means changing a reviewed
line in the same pull request, and the contract fails in both directions if the
table and the workflows disagree.

Every job in `code_style.yml`, `coverage.yml`, `codescene-coverage.yml`,
`e2e.yml` and `test.yml` carries the shared `ci-telemetry-start` and
`ci-telemetry-finish` actions from leynos/shared-actions, pinned to one commit.
Start runs before the job's ordinary work. The checkout and the disk clean-up
may precede it, and in the small jobs (the Windows jobs, `audit`,
`version-check` and the compile-contract jobs) it is the first step and the
checkout follows. Finish runs after the job's work with `if: always()`, and
only a cache save may follow it. Together they record the busy cores (average,
95th percentile and maximum), the peak memory in use and the low-water free
disk mark, and print one `DF12_CI_TELEMETRY` line that the central CI
observability collector reads from the job log; the same numbers appear in the
job summary. The only jobs without the pair are the four roll-ups that run one
step over `needs` (`ROLL_UPS` in `tests/workflow_contracts/_telemetry.py`),
which the collector excuses by name. A job added later without the pair is not
excused: the collector reads it as a missing record. A job with `setup-rust`
also passes its `sccache-status` to finish and reports the statistics through
`sccache-report`, so the record carries the hit ratio and a fallback never
reads as a healthy cache. `ci_telemetry_test.py` holds all of this, including
the pin. That suite parses the workflows, so it proves the wiring without
running it. `ci-telemetry-boundary.yml` is the workflow that runs the pinned
actions end to end. Its first job fails a step on purpose and
`scripts/assert_telemetry_boundary.py` checks the record file the finish action
publishes, including the presence and nullness of every documented sccache
field. A step cannot read another step's log, so its second job downloads the
completed log and `scripts/verify_telemetry_marker.py` checks that exactly one
`DF12_CI_TELEMETRY` line, carrying the expected record, appeared in the
completed job log and was available to the collector. Both scripts share the
pure checks in `scripts/telemetry_record_checks.py`.

The verifier reads the attempt-scoped job listing, because the run-level jobs
endpoint reports only each job's latest attempt: re-running just the verifier
raises its attempt while the boundary job keeps the attempt it succeeded in.
`scripts/select_boundary_job.py` picks the earliest-started job with the
boundary job's name, which skips the placeholder a skipped job echoes at every
attempt, and refuses a listing that holds no such job or two executions it
cannot tell apart. The expected attempt comes from the boundary job's output,
never from the verifier's own `GITHUB_RUN_ATTEMPT`, which GitHub does not let a
step override. `boundary_job_selection_test.py` holds the selector's behaviour
and its generated listings, `ci_telemetry_boundary_test.py` holds the workflow
and record contracts, and `ci_telemetry_properties_test.py` generates the
telemetry step faults. Two rules make the measurement necessary rather than
decorative:

- **Peaks belong to the shape, not the workload.** Cargo scales parallelism with
  the processor count, so a peak measured on one shape does not transfer to
  another. Measure on the shape you intend to use.
- **The cold writer sets the floor.** A shape that fits the warm run can still
  kill the one run that has to succeed to create the cache generation, because
  the cold run compiles everything. Quote both numbers when resizing.

Reporting with `if: always()` is the point rather than a nicety: a job killed
by its shape is exactly the job whose peak decides the next move, and a
success-only report loses it. Timeouts are raised before a shape shrinks, never
after; a smaller shape compiles for longer, and the budget is a hang detector
sized at roughly three times the measured cold cost, not a target.

Do not run the telemetry on a job whose output is a timing.
`ci-telemetry-start` samples every ten seconds, which is negligible against a
compile and is interference in a benchmark.

#### Scheduled work never uses a paid runner

A developer waiting on a gate is the only thing an Ubicloud runner is bought
for. Cron work has nobody waiting, so it runs GitHub-hosted, which costs this
repository nothing because it is public.

The rule is easy to break without touching a runner label, and Axinite did. The
removed `staging-ci.yml` put every job it owned on `ubuntu-latest` and still
spent about £22 a month on `ubicloud-standard-8`, because two of its jobs were
`uses:` callers into `test.yml` and `e2e.yml`, whose jobs are Ubicloud for the
developer path. Nothing in the calling workflow showed it.
`tests/workflow_contracts/scheduled_placement_test.py` therefore follows local
reusable-workflow calls, transitively, and applies the rule to every job it
reaches. It also skips a job whose own guard excludes a scheduled event, since
such a job is never dispatched in that context and costs nothing.

That contract is what makes the daily full-suite run safe.
`mutation-testing.yml` calls `test.yml` and `e2e.yml`, so every job in both
must land GitHub-hosted when a schedule triggers them, and the contract fails
if any stops doing so.

#### The daily full suite

There is no staging promotion pipeline. It was removed: it had failed every one
of its 488 scheduled runs on a `GH_RELEASES_MANAGER_APP_ID` this repository
does not hold, so nothing was ever promoted, while the two jobs that did not
depend on that secret ran the full suite hourly on paid runners and threw the
result away.

The signal it was meant to give, a regular full-suite run against the trunk,
now sits in `mutation-testing.yml`, which already runs daily and is already
informational. It calls `test.yml` and `e2e.yml` directly, so the suite it runs
is the one a developer sees rather than a copy that can drift. Nothing gates on
it: a failure there means `main` needs attention, not that a merge is blocked.

The `staging` branch and `claude-review.yml` are gone too, removed deliberately
once the pipeline was. The review workflow only ever fired on a
`staging-promotion` label that the removed promotion job applied, and had been
skipped or cancelled in all 567 of its runs.

The mutants job in `mutation-testing.yml` runs on `ubuntu-24.04`, not
`ubuntu-latest`: the pinned PostgreSQL 17.11.0 build needs `libxml2.so.2`,
which Ubuntu 26.04 no longer ships. The scheduled runs of `audit.yml`,
`formal-verification.yml`, `mutation-testing.yml` and `rust-boundaries.yml`
each end in a `report-failure` job, which holds `issues: write` and records a
failed or cancelled run as an issue.

`tests/workflow_contracts/staging_removal_test.py` keeps all three removed.
That is worth a contract because none of it fails loudly on its own: a workflow
filtered on a branch that does not exist, or a job guarded by a label nobody
applies, simply never runs. It costs nothing, reports nothing, and reads as
working configuration. The contract inspects the fields where a branch name
acts, trigger filters, checkout refs, and the conditions, scripts and action
references a branch can be compared in, and inside those it matches only the
forms that name a branch, each bounded so a longer name cannot match:
`refs/heads/staging`, a quoted operand, or an `@` reference. A checkout `ref`
is compared against both the bare and the qualified spelling, because both
check out the same branch. History in a comment survives, and so does a job
called `deploy-staging` or an `environment: staging`, because a contract that
fails legitimate work is as much a defect as one that misses a real reference.

A workflow that is both a developer gate and a cron cannot answer the question
with a fixed label, so the label follows the event:

```yaml
    runs-on: >-
      ${{ github.event_name == 'schedule' && 'ubuntu-latest'
      || 'ubicloud-standard-4' }}
```

`e2e.yml` uses this for its `build` and `test` jobs: Ubicloud on the
path-filtered pull-request run, where the wall time is felt, and GitHub-hosted
when the daily schedule of `mutation-testing.yml` calls it, where it is not.

#### The fork fallback

A pull request from a fork cannot obtain an Ubicloud runner. The pool belongs
to this repository and the fork's run does not reach it, so a lane that asks
for one does not fail: it queues, waits, and is eventually reported as a stuck
or cancelled check on somebody else's contribution, which reads as this
repository being broken. Every lane a `pull_request` can dispatch therefore
names a GitHub-hosted runner for that case. A pull request Dependabot opened
takes the same hosted arm: hosted minutes cost nothing on a public repository,
and Dependabot opens many pull requests, which therefore run on the hosted pool
without Ubicloud's cache store. The condition tests the pull request's author,
not `github.actor`, because the actor is whoever triggered the run, so a person
pushing to a Dependabot branch would flip the runner:

```yaml
    runs-on: >-
      ${{ (github.event.pull_request.head.repo.fork
      || github.event.pull_request.user.login == 'dependabot[bot]')
      && 'ubuntu-latest' || 'ubicloud-standard-4' }}
```

A lane that also serves a cron composes both conditions in one expression, in
that order, because `runs-on` is the only place either distinction can live:

```yaml
    runs-on: >-
      ${{ github.event_name == 'schedule' && 'ubuntu-latest'
      || (github.event.pull_request.head.repo.fork
      || github.event.pull_request.user.login == 'dependabot[bot]')
      && 'ubuntu-latest' || 'ubicloud-standard-2' }}
```

The reader splits the chain on the `||` outside parentheses, so the hosted
condition's own `||` is not a chain separator, and it recognizes that condition
only as written (the fork field, then the Dependabot author).

`Job.runner_labels` reads a chain of any length and reports every distinct
label, so a lane still answers `uses_ubicloud` and stays inside the timeout,
sizing and sccache contracts. `Job.labels_for_event` answers which arm an event
selects, and it answers a fork or Dependabot condition false on purpose: these
contracts ask what a lane costs this repository, a fork's run costs nothing
here, and reading the fork arm as the pull-request answer would report every
one of these lanes as free while hiding the shape they buy for a branch pull
request. A chain the helpers cannot read, one with no fallback arm or naming a
condition they cannot evaluate, stays one opaque label rather than being split
into arms nobody checked.

`tests/workflow_contracts/fork_fallback_test.py` asserts the exact hosted
condition rather than the shape, because the failure worth stopping looks
right. Swapping `head.repo.fork` for `head.repo.private` leaves an expression
of the same shape with the same two labels; it sends every branch pull request
to a free runner while a fork's still queues for a paid one, and nothing in the
workflow shows it. The contract also asserts the other direction, that a branch
pull request still selects the Ubicloud shape, so a lane rewritten to send
every pull request to `ubuntu-latest` fails rather than passing as a fallback.
It reads the arms in order, too: an arm ahead of the fork arm that selects
Ubicloud on a pull request takes a fork's run first, so it fails even though
the fork field and its hosted label are both present further along. An earlier
cron arm is fine, since a pull request cannot take it.

Reading either expression as one opaque label would drop the job out of the
placement, timeout, sizing and sccache contracts at once, which is the failure
mode the helper tests pin. The same holds for an expression written as an item
of a `runs-on` list: GitHub evaluates it, but the reader never splits a list
item, so any expression there is refused as unreadable. The readings live in
`_fork_lanes.py`, and `fork_lanes_test.py` states each shape they refuse.

### Postgres tests and the embedded cluster

The Postgres-backed tests run against a cluster the test process owns, not a
service container and never a host PostgreSQL. `src/testing/postgres.rs` is the
one door: `try_test_pg_db` returns a `TestDatabase` that derefs to `PgBackend`.
With `TEST_DATABASE_URL` set it uses that database, skipping only when nothing
answers and the lane did not promise one (`AXINITE_REQUIRE_POSTGRES`).
Otherwise, on Linux with `embedded-postgres`,
`src/testing/postgres/embedded.rs` bootstraps PostgreSQL 17.11 through
`pg-embed-setup-unpriv` 0.7, migrates one template database named after a hash
of `migrations/`, and clones a fresh database per test that is dropped when the
test ends. A bootstrap failure is a test failure, never a skip: it means the
harness is broken, not that nobody provided a database. There is no fallback to
`localhost` (user ruling, 2026-09-23).

The `embedded-postgres` feature is separate from `test-helpers` so that the
libSQL-only legs, which enable `test-helpers`, do not build the library's
dependency graph for a fixture they never compile. The Makefile's
`TEST_FEATURES` and the PostgreSQL legs of CI (`test.yml`'s default leg,
`coverage.yml`'s default and all-features legs and the mutation run) enable it;
the libSQL-only legs and `libsql-test-helpers` do not. A PostgreSQL leg that
omits it has no database source, so its PostgreSQL tests skip, or fail where
the lane promised a database (`AXINITE_REQUIRE_POSTGRES`).

Isolation is the point. The tests used to share one database and keep out of
each other's way by convention, with fresh UUIDs and targeted `DELETE`
statements; one clean-up deletes by user id, which is safe only while no two
tests choose the same user. A database per test removes the question.

#### Configuration lives in `.cargo/config.toml`

The library reads its configuration from the environment during bootstrap, and
a test process must not set its own environment once threads exist. nextest's
configuration has no `env` key, so the values are in `.cargo/config.toml`'s
`[env]`, which Cargo applies to every process it runs, and which a value
already in the environment overrides:

| Variable                                                  | Value                                    | Why                                                                                           |
| --------------------------------------------------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------- |
| `PG_VERSION_REQ`                                          | `=17.11.0`                               | The extension hook matches archives on major and minor together; CI's former service ran pg16 |
| `PG_EXTENSIONS`                                           | `vector`                                 | `migrations/V1__initial.sql` runs `CREATE EXTENSION vector`                                   |
| `PG_EXTENSIONS_MANIFEST`, `PG_EXTENSIONS_MANIFEST_SHA256` | df12-pg-extensions v1.0.0 and its digest | The pinned manifest pins every archive it lists                                               |
| `PG_MAX_CONNECTIONS`                                      | `64`                                     | Sixteen concurrent tests at two connections each, with headroom                               |
| `PG_EMBED_ROOT`                                           | `target/pg-embed`                        | A per-checkout install root, so no other project's cluster can break this one                 |

*Table: the embedded cluster's configuration.*

The `pg-embed` nextest group caps the PostgreSQL modules at sixteen threads to
fit that connection budget; every other test runs at full parallelism. A
process that is not started by Cargo does not get these values, and the fixture
then fails with a message saying so rather than letting the first migration
fail on a missing `vector` control file.

**Every synchronous cluster call runs on a blocking worker.** The handle's
methods each build and tear down a Tokio runtime internally, and dropping a
runtime inside a `#[tokio::test]` panics with "Cannot drop a runtime in a
context where blocking is not allowed". The same applies to the guard that
drops the cloned database, which is moved onto a plain thread and joined.

The first run downloads PostgreSQL and the pgvector archive; later runs reuse
them from the install root and the extension cache.

### Tool installation

CI must not compile a tool it could download. Compiling `whitaker-installer` or
`merman-cli` from crates.io rebuilds a published binary on every cold run and
makes the job's duration depend on an unrelated crate's build time.

- Whitaker comes from the shared `install-whitaker` action, which downloads
  the pinned release archive, verifies its SHA-256 against the action's digest
  manifest and the release sidecar, and owns the installer cache.
- Nixie and Merman come from the shared `install-nixie` action, which installs
  pinned, checksum-verified releases of both.
- Cargo tools come from `taiki-e/install-action`, pinned to a commit SHA, with
  an explicit `tool: name@version` pin and `fallback: none`. Without
  `fallback: none` the action can fall back to `cargo-binstall`, which in turn
  falls back to `cargo install`. Pin only a version the pinned action's
  manifest carries; a newer pin fails closed, which is correct but confusing.
- `cargo-component` is the exception. `taiki-e/install-action` carries no
  manifest for it, so it comes from `cargo-binstall` with
  `--strategies crate-meta-data,quick-install` and an explicit version. Those
  strategies exclude the `compile` strategy, so a missing prebuilt binary fails
  the job rather than starting a build. The version is declared once per job as
  `CARGO_COMPONENT_VERSION`, aliased into the step as `CARGO_COMPONENT_PIN`,
  and read by the script as the shell variable `$CARGO_COMPONENT_PIN`. Writing
  `${{ env.CARGO_COMPONENT_PIN }}` inside the `run:` body would defeat the
  point: Actions substitutes an expression into the script before the shell
  sees it, which is the shape that makes a `run:` body injectable.
- Where a workflow hands shell to a reusable workflow, `cargo binstall` must
  carry `--strategies crate-meta-data,quick-install` for the same reason.
- Every step that runs `cargo binstall` passes
  `GITHUB_TOKEN: ${{ github.token }}` in its own step-level `env:`. Anonymous
  requests to api.github.com share a per-runner-IP rate limit, and an unlucky
  run gets a 403 on the binary download. These installs exclude the `compile`
  strategy, so that failure fails the install and the job rather than starting
  a source build. Keep the token at step scope only: a workflow- or job-level
  `GITHUB_TOKEN` would also reach every third-party action. The workflow
  contract `tests/workflow_contracts/binstall_token_test.py` fails when such a
  step loses the token or when the token moves to job or workflow scope, and
  when `test.yml` or its `mutation-testing.yml` caller lacks `contents: read`.

Every installer is followed by a probe step that runs the command, so a warm
cache that restored an unusable binary fails at the probe rather than midway
through a build. Use `--version` where the tool supports it. Nixie does not, so
its probe runs `nixie --help` instead; the point is to execute the resolved
binary, not to read a version string.

`tests/workflow_contracts/workflow_tooling_test.py` enforces all of the above,
including that each installer precedes the first step that uses its command.

### Governed Rust surfaces

`.concordat` declares which Cargo manifests the Concordat rules read as Rust
surfaces: the root `Cargo.toml` and the standalone
`tools-src/telegram/patches/grammers-crypto` patch crate, which sits outside
the root workspace and would otherwise be unreadable to the dependency-family
rule. Workspace members are read through their workspace root and are not
declared. A nested manifest is judged as a project root by the build rules only
when it carries a `[profile]` table of its own. Declare a new standalone crate
here when it is added. `enrolled: true` places the repository in the scope of
the Concordat estate rules.

### Audit exceptions

The `Makefile` lists each ignored advisory with its reason.
`scripts/verify_audit_ignore_paths.py` refuses a path-scoped ignore when its
crate gains another dependency path. Two of them end on 31 March 2027:
RUSTSEC-2026-0709 (`rquickjs-sys` through `readability-js`, issue 881) and
RUSTSEC-2026-0733 (`eventsource-stream` through `rig-core`, issue 882). For
those two crates the script also refuses any unreviewed, unpatched version. The
`rig-core` exception must be removed if Axinite starts to stream through Rig.

### Development build footprint

The Concordat `rust-dev-build-footprint` rule keeps default development builds
small. The root `Cargo.toml` sets `incremental = false` and `debug = 0` in
`[profile.dev]` and `debug = 0` for dependencies in
`[profile.dev.package."*"]`, and each standalone workspace under `channels-src`,
`tools-src` and `fuzz` sets the same two keys, so builds keep no incremental
compilation state and no debug information. The trade-off is that a debugger
sees no source-level debug information or line tables in a default development
build and every rebuild recompiles whole crates. To debug workspace crates, run
with `CARGO_PROFILE_DEV_DEBUG=true`. To debug dependencies, add
`--config 'profile.dev.package."*".debug=true'`, because the environment
variable does not override the `"*"` package table. Do not enable incremental
compilation with `CARGO_INCREMENTAL=1`; it is outside the development build
policy and the managed sccache path rejects it. `.cargo/config.toml` also sets
`[unstable] embed-metadata = false`, the native Cargo key for nightlies from
2026-07-31, so Cargo coordinates metadata output itself; no raw rustc metadata
flags are used, and the pin is not moved to suit the key. The workspace
toolchain is pinned to `nightly-2026-10-16` in `rust-toolchain.toml`; see
"Toolchain policy" in section 8.
`tests/workflow_contracts/build_footprint_test.py` holds the settings. It also
builds a one-file crate that carries the repository's own `[profile.dev]` table
and Cargo configuration under the pinned channel and reads the rustc command
line Cargo prints with `-v`, so the defaults and debug override are proved at
the Cargo boundary.

### Cache ownership

Each mutable cache path has exactly one owner and one explainable key.

| Path                                                         | Owner                                                   | Key inputs                                                                                      | Writer                                                                                                                                             |
| ------------------------------------------------------------ | ------------------------------------------------------- | ----------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `~/.cargo/registry`, `~/.cargo/git`                          | The `Restore`/`Save Cargo registry and index` step pair | `runner.os`, `runner.arch`, `runner.environment`, `hashFiles('**/Cargo.lock')`, generation `v1` | `coverage.yml` `coverage` (`all-features` leg) on Linux; `test.yml` `windows-build` (`all-features` leg) on Windows; both only on a push to `main` |
| `~/.cargo/bin/whitaker-installer`, `~/.local/share/whitaker` | The shared `install-whitaker` action                    | installer version, `hashFiles('dylint.toml')`, `runner.os`, `runner.arch`                       | The action, on any run                                                                                                                             |
| `~/.cache/uv`                                                | `astral-sh/setup-uv` with `enable-cache: true`          | The action's own lockfile hashing                                                               | The action, on any run                                                                                                                             |
| `~/.local/bin/cs-coverage`                                   | The shared `upload-codescene-coverage` action           | CodeScene CLI version                                                                           | The action, in `coverage.yml` `coverage-libsql` on `main` only                                                                                     |
| `.coverage-baseline.rust` (the ratchet baseline)             | The shared `generate-coverage` action                   | `runner.os`, `github.run_id` (newest entry wins)                                                | `coverage.yml` `coverage-libsql`, only on a push to `main`                                                                                         |

Rules that follow from the table:

- **No `target` tree is ever archived.** A target archive duplicates the
  compiler's own output caching, is invalidated far more often than the
  registry, and dominates the storage quota. The Ubicloud listing on 2026-09-03
  showed `v0-rust-*-tests` archives of 4.1 to 4.4 GB and clippy and WASM
  archives of 0.7 to 1.4 GB, all of them target trees written by
  `Swatinem/rust-cache`. That action has been removed; the registry and Git
  index stay, the build trees go.
- **Restore on pull requests, save on a push to `main` only.** A pull-request
  branch cannot publish a competing write, and the explicit condition also
  removes the wasted upload time. The guard names the `push` event as well as
  the ref, because `github.ref` reads `refs/heads/main` for a manual dispatch
  against `main` too.
- **One writer per key, and it has to be in a job that runs on a push.** The
  write sits in `coverage.yml`'s `coverage` job. `test.yml`'s `tests` job
  stands down on a push, so a save step there could never run however its own
  condition read, and for a while none did: every lane restored the key and
  nothing filled it. Only the `all-features` leg saves, because it resolves the
  widest dependency graph under `--all-features`; the other legs would race it
  for the same key. `tests/workflow_contracts/cache_ownership_test.py` asserts
  that the writer's workflow is triggered by a push to `main`, that the job's
  own guard admits that event and does not constrain the ref, and that every
  registry cache restored has a reachable writer saving the same key and paths.
  The trigger is read as GitHub reads it, `branches-ignore`, `!` patterns in
  order, and a tags-only push included (`_push_filters.py`). Key and paths are
  matched together because GitHub derives the cache version from the paths, so
  a writer sharing only the key prefix fills a cache nobody restores. The
  combined `actions/cache@` action is refused for the registry key, since it
  saves after every miss from any event. The earlier contract read the save
  step's condition alone and stayed green while the step could not run at all.
- **The save condition is exactly four conjuncts.** The writing matrix leg
  (`matrix.name == 'all-features'`, which resolves the widest dependency graph;
  the other legs would race it for the one key and the last upload would win by
  accident), the push event, the `main` ref, and the restore step's own cache
  miss, whose step ID must be one the job's restore step declares. A step ID
  nothing declares is not an error in Actions: the expression resolves to the
  empty string, the inequality holds, and the archive is re-uploaded on every
  push, so renaming the restore step's ID and leaving the condition alone costs
  upload time and reports nothing. `_cache_conditions.py` takes the expression
  apart rather than searching it, refusing a disjunction or a grouping outright
  and comparing the set of conjuncts with the approved four, because a
  substring reading accepts conditions that mean the opposite: an
  `|| github.event_name == 'schedule'` arm still contains the push text, and
  `cache-hit == 'true'` still contains the cache-hit reference while skipping
  exactly the writes the key needs. `cache_condition_test.py` drives that
  reader with the approved predicate and a mutation of each conjunct, since the
  estate's own two save steps are correct and would discriminate nothing.
- Every cache step pins `actions/cache` to
  `55cc8345863c7cc4c66a329aec7e433d2d1c52a9` (v6.1.0). Ubicloud's transparent
  cache proxy is confirmed to intercept that version's traffic, so the
  deprecated `ubicloud/cache` fork is unnecessary and would diverge from the
  GitHub-hosted Windows lane.

Do not reintroduce a target cache as a stopgap. `sccache` owns compiler output
instead; see below.

#### Manual warm-cache runs

Cache behaviour on `main` cannot be read from a pull request, so `test.yml`,
`code_style.yml`, and `coverage.yml` each accept `workflow_dispatch`.
`codescene-coverage.yml` does not: the CV-005 library allows its lane the
pull-request guard alone (see "The CV-005 contracts" below), so a warm run of
the same libsql-only selection is a dispatch of `coverage.yml`. The intended
use is the runner-migration exit evidence: merge, let the merge push write the
caches, then dispatch the same workflow against `main` twice in sequence and
compare queue time, wall time, and the sccache hit rate.

A dispatch is a reader. No save step can run, because every save names the
`push` event, and `generate-coverage` saves the ratchet baseline only on a push
to `main`, so a manual run of `coverage.yml` measures without advancing the
baseline. Otherwise a dispatch behaves like a push: every job runs, including
the GitHub-hosted Windows lanes, so a manual run is a full run. Its Ubicloud
jobs are billed by the minute like any other; the GitHub-hosted lanes are not,
because this repository is public. The trigger takes no inputs, because
`gh workflow run --ref` and the Actions UI already choose the ref.
`tests/workflow_contracts/warm_dispatch_test.py` asserts both halves.

### sccache

`sccache` is the only owner of compiler output. Every Ubicloud job that invokes
rustc wraps the compiler with it. `code_style.yml` `format` does not, because
`cargo fmt` needs the toolchain but compiles nothing, and `test.yml`
`docker-build` does not, because compilation happens inside the image where
sccache on the host cannot see it.

The wiring has three parts, and omitting any one of them is silent. The build
still succeeds; it just recompiles everything. The shared `setup-rust` action
now provides all three, pinned to `6cec89bac47a21cf756d68d638a9a510998e57f8`
(leynos/shared-actions#523; ADR 0005 there), and each job calls it before
`make install-build-tools`. `6cec89ba` is the floor: it is the first commit
whose sccache server start-up has a 60 s timeout and fails open
(shared-actions#546), where the earlier pin hard-fails the job at `Setup Rust`,
and the contract rejects any older pin.

1. **The wrapper.** `setup-rust` installs sccache, starts the server with its
   counters zeroed, and exports `RUSTC_WRAPPER` as the absolute path of the
   binary it installed. `CARGO_INCREMENTAL: "0"` stays in each job's
   environment, because sccache cannot cache incremental compilation.
2. **The endpoint.** Ubicloud's transparent cache proxy serves the Actions
   cache from a private address that the runner hands to action steps only.
   `setup-rust` republishes that address and the runtime token through
   `GITHUB_ENV`, clears `ACTIONS_CACHE_SERVICE_V2` so sccache stays on the v1
   protocol the proxy serves, and carries the cleared value past
   `mozilla-actions/sccache-action`, which sets it again as its last act. That
   clobber is why this repository once ran its own `actions/github-script`
   export and never called the action; the action now undoes it itself.
3. **The evidence.** Each job's `Report sccache statistics` step calls
   `leynos/shared-actions/.github/actions/sccache-report`, pinned to a full
   commit, with `if: always()` so a failing run still reports. It has no `run`
   command: the action prints the statistics to the log as well as the job
   summary, because the summary is not readable through the REST API. Its
   `status` input is `setup-rust`'s `sccache-status`, so a fallback stands down
   instead of publishing a table of zeros, and its `backend` input is
   `steps.setup-rust.outputs.cache-backend`, `ubicloud`, `github` or `local`,
   because `Cache location` reads `ghac` for the proxy and GitHub's own service
   alike.

Each call passes four inputs besides the pin, and each is load-bearing:

- No `toolchain` input, except on the `msrv` job. Without one `setup-rust`
  installs the toolchain `rust-toolchain.toml` names, with its components and
  `wasm32-wasip2` target, so every job follows the pin and a Dependabot bump
  moves the build and CI together. A `toolchain: stable` input would override
  the file for that job alone, which is how the earlier pin went unobserved.
- `rustflags: ''`, because the action otherwise exports
  `RUSTFLAGS=-D warnings`, and `RUSTFLAGS` displaces the `rustflags` tables in
  `.cargo/config.toml` that carry the development standard.
- `cache-provider: external`, because each job owns its Cargo registry cache.
- `install-binstall: 'false'`, because the jobs that need `cargo-binstall`
  install their pinned release through `taiki-e/install-action`.
- `expect-cache`, from the job's placement. A job that can land on a
  GitHub-hosted runner, through a schedule arm, a fork fallback or the runner
  switch, passes `any`, and there the action picks local disk. A job that runs
  only on Ubicloud passes `ubicloud`, so a missing proxy fails it rather than
  letting it compile unnoticed against local disk. A job that leaves Ubicloud
  only by the runner switch passes `ubicloud` while the switch is on and `any`
  when it is off.

`tests/workflow_contracts/sccache_test.py` holds every compiling Ubicloud job
to this. It requires one pinned `setup-rust` call with sccache on, the id
`setup-rust`, those inputs and `CARGO_INCREMENTAL: "0"`; that the call precedes
the first build; that none of the retired pieces survives (a job-level
`RUSTC_WRAPPER` or backend switch, the export, install or reset steps, or a
script starting the server); and that the report names the backend. Fixtures
prove the retired-piece reader both catches each form and leaves the report
alone. GitHub-hosted jobs may not demand the proxy.

`e2e.yml`'s `build` job is the one lane with a low hit rate, and it is left
that way deliberately. It compiles
`cargo build --no-default-features --features libsql` only on path-filtered
pull requests and dispatches, and the daily scheduled run calls it on a
GitHub-hosted runner, so nothing on `main` compiles that shape and each fresh
branch starts cold: about 7 % hits and 10 to 11 minutes on
`ubicloud-standard-8`. Its 117 to 134 write errors occur only on misses and are
consistent with concurrent cold writers racing for the same keys. At about
three runs a week the cold build costs about 20 minutes a week, less than an
unfiltered trunk writer would spend, so no trunk writer compiles it (ruling of
2026-09-25).

### One suite, one run per trigger

Nothing fails when a suite runs twice. Both runs pass, both report, and the
only evidence is the bill and the wait. This repository paid that twice over.
On a pull request `test.yml`'s libsql-only leg ran
`--no-default-features --features libsql --features test-helpers` over the
workspace, which is exactly what `codescene-coverage.yml` was already running
under instrumentation. On a push to `main` all three `test.yml` legs repeated
the three coverage shapes the split `coverage.yml` pipeline had just measured:
two matrix legs in `coverage` and one separate libsql-only `coverage-libsql`
job. The GitHub tool crate was worse: it rode along inside `make test`, so it
ran once per leg, three times a trigger.

The rule is now one lane per suite per trigger, and which lane it is depends on
the trigger:

| Trigger                                     | Workspace suite                                                                            | GitHub tool crate              | libSQL TLS transport                | Telegram channel crate      |
| ------------------------------------------- | ------------------------------------------------------------------------------------------ | ------------------------------ | ----------------------------------- | --------------------------- |
| `pull_request`                              | `test.yml` `tests`, default leg; `codescene-coverage.yml` `coverage-check` for libsql-only | `test.yml` `github-tool-tests` | `test.yml` `libsql-transport-tests` | `test.yml` `telegram-tests` |
| `push` to `main`                            | `coverage.yml` `coverage` (two matrix legs), `coverage.yml` `coverage-libsql`              | `test.yml` `github-tool-tests` | `test.yml` `libsql-transport-tests` | `test.yml` `telegram-tests` |
| `workflow_dispatch`                         | `test.yml` `tests`, default and libsql-only legs                                           | `test.yml` `github-tool-tests` | `test.yml` `libsql-transport-tests` | `test.yml` `telegram-tests` |
| `schedule` (through `mutation-testing.yml`) | `test.yml` `tests`, default and libsql-only legs                                           | `test.yml` `github-tool-tests` | `test.yml` `libsql-transport-tests` | `test.yml` `telegram-tests` |

Three mechanisms carry that, and each is worth knowing before changing a lane:

- **`tests` stands down on a push.** Its guard is
  `github.event_name != 'push'`, an inequality on purpose: a trigger added
  later runs the suite by default rather than silently losing it.
- **Its leg list follows the event.** The legs are an expression, not a static
  list with `exclude`, because `exclude` cannot remove an `include` entry:
  GitHub processes `include` afterwards and documents it as the way to add an
  excluded combination back, which is precisely what it would do here.
- **The roll-up asserts the result it expects rather than tolerating a skip.**
  `run-tests` computes `EXPECTED_TESTS_RESULT` from the event, `skipped` on a
  push and `success` everywhere else, so a leg that vanishes for any other
  reason is still a failure. The roll-up also requires `libsql-transport-tests`
  to succeed on every trigger.
  `tests/workflow_contracts/run_tests_gate_test.py` holds that expectation to
  both arms, and holds the roll-up's dependency list, the jobs its loop walks
  and the names its `case` can answer for equal in both directions. A job
  missing from `needs` reports `skipped` forever; one missing from the loop is
  never looked at; and one missing from the `case` leaves `result` holding the
  previous iteration's value, so the roll-up reports another job's outcome
  under this one's name. The same file asserts `if: always()`, without which
  the roll-up stands down exactly when an upstream job does.
- **A leg is what it runs, not what it is called.** `tests` had a leg named
  `all-features` which passed `--features postgres,libsql,html-to-markdown` and
  no `--no-default-features`. All three are members of `default`, so Cargo
  built that leg exactly as it built the leg passing no flags at all, `docker`
  included: two paid legs, one suite, for as long as anyone had been reading
  the names. It is gone. Running the suite under the features `default` leaves
  out is `coverage.yml`'s all-features leg, which passes `--all-features` and
  means it.

The profile is part of that, and it is the half most easily missed. The default
profile excludes the `trybuild` compile-contract binary, while `ci` runs both
required contract binaries. Each `trybuild::TestCases` session shares a
generated Cargo project and lock while it prepares dependencies, compiles
fixtures, and runs them. `schema_helpers_ui` includes its accepted call-site
fixtures in the ordinary integration target, which compiles before nextest
starts its test timer. The `test.yml` legs use `NEXTEST_PROFILE=ci`. Coverage
uses a separate `coverage` profile: the main workflow runs the contracts in an
uninstrumented matrix job for default, libSQL-only and all-features, and the PR
ratchet runs them in an uninstrumented libSQL-only job. Both coverage actions
use `NEXTEST_PROFILE=coverage`, which excludes the two contract binaries from
the instrumented test run while the separate required jobs retain their full
feature selections.

`tools-src/github` and `channels-src/telegram` are excluded from the workspace,
so `--workspace` cannot reach either however wide the feature set. The private
libSQL TLS transport also has a dedicated lane so its feature-specific tests
run once per CI trigger. `make test` runs `test-workspace`, `test-github-tool`
and `test-libsql-transport`, the three suites CI runs on separate lanes.

`make test` does not run the Telegram channel's tests. They run on CI's
`telegram-tests` lane alone, so after changing `channels-src/telegram`, run
them locally with `cargo test --manifest-path channels-src/telegram/Cargo.toml`.

`tests/workflow_contracts/suite_duplication_test.py` holds both halves of the
rule, over a reading in `_suite_reader.py`, `_suite_keys.py` and
`_suite_targets.py` that `suite_reader_test.py` and `suite_key_test.py`
unit-test on their own. It reads what each lane runs rather than what it is
called, resolving a leg's `${{ matrix.flags }}` and a step's `TEST_FEATURES`
and comparing feature selections as sets, so `--features a,b` and
`--features a --features b` are one run while `--all-features` stays distinct
from a list that happens to name every feature today. It resolves each
command's defaults before comparing, reading the `default` list from the root
`Cargo.toml`, because a command that does not pass `--no-default-features` gets
them whether it names them or not; without that step the duplicate leg above
keyed as distinct work and the contract passed over it. It then asserts three
things: that no paid trigger runs one scope twice, that every scope still runs
on every trigger that runs any, and that the workspace suite runs under the
`ci` profile wherever it runs. The second and third are there because removing
a duplicate lane, removing the only lane, and replacing a lane with a narrower
one look identical in a diff and identical in a green run.

The last two cover `workflow_dispatch` as well as the two paid triggers, since
both changed workflows declare it and a dispatch is a full run: the leg list,
the suites and the profile are all expected to be complete there, and the
dispatch arm of the matrix would otherwise be free to drift. The de-duplication
assertion deliberately stops at the paid triggers. A dispatch runs the test
lanes and the coverage lanes together on purpose, because that is what someone
reaching for the button is asking for, and nobody is waiting on the result.

The required contexts do not change. `main`'s ruleset requires the roll-ups,
`Run Tests`, `Code Style (fmt + clippy)` and `Regression test enforcement`, not
the individual legs, so a leg that stops running on a trigger is not a missing
required check. `Run Tests` gains `GitHub Tool Tests` as a dependency, which
keeps the new lane inside the gate.

### CodeScene coverage publication

Only `main` publishes coverage to CodeScene, and no lane a pull request can
start contacts it at all. CodeScene accepts coverage only for a branch it
analyses, and a pull-request lane holding the token puts the credential on the
fork-facing side of the repository. What the pull request gets instead is a
ratchet.

- `codescene-coverage.yml` `coverage-check` (check name "Coverage Ratchet")
  runs the libsql-only suite through the shared `generate-coverage` action with
  `with-ratchet: 'true'` and `publish-artefact: 'false'`. It fails when
  coverage falls below the stored baseline, and it holds no token. The file
  keeps its old name so the contracts and this guide stay stable.
- The ratchet runs on a GitHub-hosted runner, which reads GitHub's cache, not
  Ubicloud's. So `coverage-libsql` hands its figure to the hosted
  `coverage-baseline` job, which saves the baseline there.
- `coverage.yml` is the one publisher and `coverage-libsql` is its one
  baseline measurer. It runs `generate-coverage` with exactly the lane's
  selection, so the baseline it saves on a push to `main` measures what the
  pull requests are compared on, and only that job uploads to CodeScene. It is
  a job of its own, not a matrix leg of `coverage`, because the CV-005 library
  refuses an `if` on the generate step. Its permissions are `contents: read`
  alone; the Codecov OIDC upload of its report runs in `codecov-libsql`, which
  reads `lcov.info` from an artefact.
- The upload step passes the token as the action's `access-token` input and
  never through an `env`: the action is composite, and a step's environment
  reaches every step nested inside it. Whether the token exists is decided by a
  step with the id `codescene-token` whose one command is
  `echo "available=${{ secrets.CS_ACCESS_TOKEN != '' }}" >> "$GITHUB_OUTPUT"`.
  The expression is evaluated before the shell runs, so nothing is bound and no
  shell conditional can neutralize the write.
- The check step comes after the coverage step and before the upload, and the
  upload is guarded on that output and on `github.ref == 'refs/heads/main'`,
  joined by `&&` alone: no `workflow_dispatch` disjunct, no widening. The ref
  guard is needed because `workflow_dispatch` can name any branch. The ratchet
  does not depend on the token: it runs, and fails the job on a regression,
  whether or not the token exists. A skipped upload therefore proves nothing
  about provisioning, and only a run on `main` that reaches the uploader and
  receives CodeScene's acknowledgement proves that CodeScene got a report.
- The workflow's concurrency group is
  `${{ github.workflow }}-${{ github.ref }}`, keyed on the workflow and the ref
  alone, and never cancels. A cancelled run abandons its upload and its
  baseline; with no cancellation GitHub keeps one pending run per group, so
  among triggered runs (pushes and dispatches) a newer one replaces an older
  pending one and the latest push's baseline stands. A manual "Re-run jobs" on
  an older `main` run is an operator action outside that ordering: it keeps its
  old SHA, so it republishes that commit's coverage and baseline until the next
  push supersedes them. An event in the key would let a dispatch and a push to
  `main` race. Because a dispatch saves no baseline, a dispatch that replaces a
  pending push leaves the baseline one commit behind until the next push to
  `main`.
- Merges made by the automerge workflow (`dependabot-automerge.yml`, which
  enables auto-merge with `GITHUB_TOKEN`) fire no push event, so they reach
  neither the upload nor the baseline: the Dependabot merge commits on `main`
  have no `coverage.yml` push run. That is a known exception. A dispatch on
  `main` re-runs the upload, but `generate-coverage` saves the baseline only
  for a push to `main` (`publish-coverage-baseline`), so a dispatch leaves the
  baseline where the last push put it. No schedule is added, and no trigger
  exists to close the gap.
- Both shared actions are pinned to a full commit SHA (the CV-005 library for
  the uploader, `workflow_tooling_test.py` for every shared-actions reference),
  and nothing passes the withdrawn `installer-checksum` input or the
  `CODESCENE_CLI_SHA256` variable (the library counts either as contacting
  CodeScene). The pins must stay at `a5765019` or a commit descended from it,
  since that is where the checksum inputs were withdrawn. The contract does not
  check that ancestry: it would have to list the current SHAs, and "Workflow
  pins and Dependabot" above forbids that. Dependabot only moves a pin forward,
  so the floor holds unless someone downgrades a pin by hand, and review
  catches that.
- The publisher job declares `environment: codescene`. That environment's
  branch policy admits `main` alone, and the CodeScene token is to live there,
  so only a job deploying from `main` can read it. Every job that calls the
  uploader declares the environment, as a name or as `{name: codescene}`; no
  other job declares it; and no job in a workflow a pull request can start
  declares it. The declaration is on the whole `coverage-libsql` job, so a
  `workflow_dispatch` from any branch other than `main` is refused at the
  environment before any step of the publisher runs; the matrix `coverage` jobs
  do not declare it and run anywhere. The shared CV-005 library holds the
  placement. A non-`main` dispatch of the publisher is therefore not a proof
  route: the evidence for a change to it is the pull-request lane's run, the
  offline contracts, and the first run on `main` after it merges.
- The environment exists with a custom deployment policy that admits the
  `main` branch alone, and `CS_ACCESS_TOKEN` is an environment secret there,
  with no repository-level secret behind it. Neither fact is in Git: the
  workflow declaration does not create or protect the environment, so read both
  back from the API (`environments/codescene`, its `deployment-branch-policies`
  and its `secrets`) before relying on them.

The shared CV-005 library holds the estate to all of this. The pull-request
surface it checks is every workflow a pull-request, review or merge-queue event
starts, every `workflow_run` chained onto one, and everything those call through
`./` or `$/`, followed transitively. Across that surface, no key or scalar may
name the token, the uploader, the CLI or `codescene.io`, and no job may forward
`secrets: inherit`. Its own suite drives each clause, and its mutation ledger
proves each one. The tree is read through a loader that refuses a duplicated
key and reads `on:` in each of its three shapes.

The [CI coverage design](ci-coverage-design.md) records the design these
operators' notes describe: the CV-005 trust boundary that keeps publication on
`main`, the ownership of the coverage baseline, and the hand-off of the libSQL
report to Codecov. It shares the pinned contract in `.github/cv005.toml` and
the workflows this section reads, so a change to either belongs in both.

### Writing a workflow contract

Every contract in `tests/workflow_contracts/` reads one parsed view of
`.github/workflows`, provided by `_workflow_files.py` and `_estate.py`. A
module with no `_test` suffix is imported as a helper rather than collected.
Run the suite with `make test-workflow-contracts`.

The suite requires Node.js: some Make command-contract tests run
`make check-fmt` with a restricted `PATH`, and `mdtablefix` invokes `node` via
`/usr/bin/env`.

The helpers divide by question, and a contract should reach for the narrowest
one that answers its own:

| Module                 | Answers                                                                                         |
| ---------------------- | ----------------------------------------------------------------------------------------------- |
| `_sources.py`          | What a file on disk says. The only module that touches one                                      |
| `_shell.py`            | Where one shell command in a step's `run:` block ends and the next begins                       |
| `_estate.py`           | What workflows this repository declares, read and parsed once                                   |
| `_workflow_files.py`   | How workflow text becomes documents and jobs, and the thin file-reading edge                    |
| `_workflow_policy.py`  | What a job declares: its runners and steps, and whether it builds or tests                      |
| `_telemetry.py`        | What the telemetry and sccache checks require of one job's steps, and which roll-ups are exempt |
| `_trigger_reading.py`  | Which events a workflow and a job admit, and which matrix legs an event expands to              |
| `_runs_on.py`          | What one chained `runs-on` expression resolves to for an event                                  |
| `_suite_targets.py`    | What a Make target runs, and what features the root manifest enables by default                 |
| `_suite_keys.py`       | What one command selects: its feature set, as a set, and its nextest profile                    |
| `_suite_reader.py`     | What each lane actually executes, leg by leg, keyed by the work it does                         |
| `_cache_conditions.py` | Whether a cache save step's `if` expression is the approved predicate                           |
| `_cache_policy.py`     | What a cache step archives under which key, and whether its job can write on `main`             |
| `_push_filters.py`     | Whether a workflow's push trigger admits a branch, glob by glob                                 |
| `_fork_lanes.py`       | What a pull-request lane's `runs-on` gives a fork, arm by arm                                   |

Each of these is pure in what it is handed. The public readers take parsed
documents, command text or Makefile text and return values; none of them opens
a file. The reading happens at one boundary instead: `read_default_features`,
`read_makefile` and `read_estate`, called from the `defaults` and `estate`
fixtures in `conftest.py`. `_sources.py` converts a missing or undecodable
file, and a manifest that is not TOML, into a `SourceError` that names the path;
`_estate.py` converts a workflow that is not YAML, or whose root is not a
mapping, the same way. A contract that judges one named workflow, such as
`run_tests_gate_test.py` reading `test.yml`, goes through `read_workflow` in
`_estate.py`, which makes both conversions for a single file; it does not reach
past the boundary with `load`.

The reason is where the failure lands. A module-level snapshot taken during
import turns a bad file into a collection error naming neither the file nor a
test. Read from a fixture, the same fault fails the contracts that asked for
the file, by name and with the path in the message. `source_boundary_test.py`
states each conversion.

Two consequences of that are easy to get wrong.

**A contract that asserts one job per test cannot take the fixture.** A
parameter list and its identifiers are fixed while pytest collects. Such a
module, `cache_ownership_test.py` or `fork_fallback_test.py`, names a
`JOB_SELECTOR` without calling it, and `pytest_generate_tests` in `conftest.py`
calls it during collection and parametrizes each test's `job` argument. The
selector reads through `estate_source` or `estate_jobs` in `_estate.py`. A
`SourceError` it raises becomes the one parameter, identified by the file, and
the `job` fixture fails that test with the message, so an unreadable workflow
is a named test failure rather than a collection error. A selector that returns
no jobs is replaced the same way, by one parameter the fixture fails naming the
module, since pytest reports a test parametrized over nothing as a skip.
`job_collection_test.py` drives that path. Anything that merely iterates the
estate takes the fixture.

**Every estate handed to a contract is a copy.** The outer mapping is a proxy,
so no contract can add or replace a workflow, but a proxy is shallow and the
documents beneath it are ordinary dictionaries and lists. A contract appending
to one job's `steps` would otherwise change what a later contract judges, and
the failure would name the later contract, about a reading that was gone by the
time anyone looked. Parsing is cached, at session scope for the fixture and
once per process for `estate_source` and `estate_jobs`; all three hand out a
deep copy made by `isolated`, so the cached parse itself never leaves
`_estate.py`. `estate_boundary_test.py` states each conversion on every public
reading and alters a copy to show the next reading is unchanged.

`read_workflows` is the unfiltered reading and `read_estate` drops the
dist-generated release workflow on top of it. The generic suite contracts
exclude that file because cargo-dist generates it and the repository then
maintains it by hand; the placement and cache contracts do read it, in order to
exempt it by name, which is a statement they make rather than one the reader
makes for them.

The suite needs Python 3.11 or newer. `nextest_config.py` parses
`.config/nextest.toml` with the standard library's `tomllib`, which arrived in
3.11, so an older interpreter fails at import rather than with a useful
message. Nothing else here reaches outside the standard library except the
three packages the target provisions: `uv run` supplies `pytest`, `PyYAML` and
`Hypothesis` for the duration of the run, so no virtual environment is created
and nothing is installed into the repository. The target names those versions,
and it is the only place they are named.

That is deliberate. These contracts read configuration and workflow text; they
import nothing from the crate, so they stay runnable without a coverage build
or a populated target directory.

One module is the exception, and it is worth saying why.
`nextest_boundary_test.py` and `compile_contract_group_test.py` hand
`.config/nextest.toml` to `cargo nextest` itself, so they need `cargo` and
`cargo-nextest` on `PATH`, which `make test` requires anyway. They build no
part of this crate: the run happens in
`tests/workflow_contracts/fixtures/nextest_boundary`, a dependency-free crate
with the two named compile-contract binaries, multiple tests in each, and an
ordinary `slow` binary. Its source is copied outside the tree to avoid
inheriting the repository linker config; build artefacts go to the ignored
repository `target` directory and use the shared Cargo package cache. The
toolchain requirement is asserted rather than skipped, because a contract that
skips itself in CI is a contract that is not running.

`Job` is the unit of assertion. It carries the workflow file name, the job's
key under `jobs:`, and the job's parsed body, and it prints as
`workflow.yml:job-id` so an assertion message names the job without extra
formatting. Its properties answer the questions the contracts actually ask:

| Property                           | Answers                                                    |
| ---------------------------------- | ---------------------------------------------------------- |
| `runner_labels`                    | Every label the job requests, as a tuple                   |
| `runs_on`                          | The single label, or `None` when there are none or several |
| `runner_summary`                   | The labels joined for an assertion message, or `<none>`    |
| `uses_ubicloud`, `ubicloud_labels` | Whether and which labels carry the Ubicloud prefix         |
| `steps`                            | The job's step mappings, skipping anything that is not one |

The free functions in `_workflow_files.py` split in two, and the split is
deliberate. `parse_workflow`, `declared_jobs_in`, and `jobs_of` are pure: they
take workflow text or an already-parsed mapping, so a test can exercise them
without writing a file. `load`, `declared_jobs`, `jobs_in`, and `jobs` are the
file-reading edge and do nothing but read and delegate. `workflow_paths` takes
the directory to scan and defaults to the estate's, which is what lets a test
point the same scan at a temporary tree. The classification helpers in
`_workflow_policy.py`, `step_text` and `builds_or_tests`, are pure as well, as
are the cache readers in `_cache_policy.py`.

Two behaviours are load-bearing and easy to get wrong.

**Every supported form must be read.** `runs-on` accepts a scalar label, a list
of labels, and a `{group, labels}` mapping whose `labels` is itself a scalar or
a list. `workflow_paths` accepts both `.yml` and `.yaml`, because GitHub does.
A form the helpers fail to read reports no labels or no workflow, and the job
then passes the placement, timeout, cache, and sccache contracts by being
invisible to them. That is a worse outcome than a wrong answer, because the
suite stays green. `workflow_policy_helpers_test.py` covers every form directly
and adds Hypothesis properties asserting that the equivalent spellings agree.

**Malformed input is skipped, never half-read.** A job body that is not a
mapping yields no `Job`; a step that is not a mapping is dropped; a `path:`
input that is not a string yields no cache paths. Only `parse_workflow` raises,
because a document that is not a mapping is not a workflow at all. Contracts
that care about a malformed job report it by name instead.

When adding a contract, assert the behaviour rather than the decoration around
it. Checking that an sccache export step logs the right messages proves nothing
if the script never calls `core.exportVariable`; checking that an installer
exists proves nothing if nothing runs the binary afterwards. A useful test for
a new contract is to delete the thing it guards and confirm the suite goes red.

#### Reading the filesystem: the acquisition boundary

Every other reader in `tests/workflow_contracts/` is a query. It takes a
directory or a path, returns lanes, profiles or binary names, and its return
type says nothing about the filesystem underneath. That shape is the hazard
these contracts are most exposed to, because the failure mode is silence rather
than an error: a directory that cannot be read comes back as an empty result,
the caller reads it as a tree with no workflows and no compile contracts, and
every assertion over it passes over nothing while the suite reports success.

`contract_sources.py` is where that silence is converted into a failure. It
holds the filesystem calls the suite makes and nothing else, so the pure
readers above it can be read as the queries they look like.

**Three calls, three failures.** Reading a file's text, listing a directory,
and asking whether an entry is a directory. Each reports `SourceReadError`,
which carries the path it is about and chains the cause. The third was added
last and is the least obvious: `Path.is_dir` looks like a question rather than
a filesystem call, and it answers `False` for an entry it could not `stat`,
which makes an unreadable subdirectory indistinguishable from an ordinary file.
The nested sweep then descends into nothing.

`SourceReadError` keeps `OSError` as its base, so a caller already catching
`OSError` keeps catching these. Its `path` attribute names the file or
directory the fault is about, which is what a failure message otherwise lacks:
a bare `OSError` names an errno, and a `UnicodeDecodeError` names a byte
offset, and neither says which contract was reading what. A file that is not
UTF-8 is reported the same way, because a contract cannot read what a file says
if it cannot decode it.

**Enumerate, do not glob.** From Python 3.13 `Path.glob` suppresses the errors
raised while scanning, so an unreadable directory passes `is_dir` and yields
nothing, exactly as an empty one does. Neither a pre-check nor a `try` around
the call can see it: there is no exception left to catch and nothing about the
result to doubt. `matching_entries` therefore lists with `iterdir` and matches
names afterwards.

**An answer is not a failure.** The directory test reports every `OSError`
except `ENOENT` and `ENOTDIR`. A dangling symlink is not a directory and a path
under a file is not a directory; both are definite answers, and turning them
into failures would break sweeps over ordinary trees. Every other errno means
the question went unanswered, and an unanswered question is reported rather
than guessed.

When adding an acquisition function, add it to the tables in
`acquisition_boundary_test.py`. `ENTRY_POINTS` drives each at a path that does
not exist; `DIRECTORY_SWEEPS` drives each at a directory that exists and cannot
be read. Both are enumerated by hand rather than discovered, because the point
of the tables is that somebody decided each of these reaches the filesystem.
The permission cases skip on Windows, whose `chmod` only toggles a read-only
bit, and under `root`, which reads a directory whatever its mode bits say;
without the second skip the case passes vacuously in a container.

### Dependabot update policy

`.github/dependabot.yml` is held to Concordat's DB-005 rule, but a rule audit
is evidence about one revision and nothing a later contributor edits has to
pass before it merges. The contracts in `tests/workflow_contracts/` ask the
same questions on every run, so this section states the policy they encode.

**One catch-all group, last.** Every entry ends with a group whose patterns are
`["*"]` and whose update types are `minor` and `patch`. Dependabot assigns a
dependency to the first group that matches it, so a group placed before the
catch-all that also matches everything takes the majors the catch-all
deliberately leaves ungrouped, and those arrive in a pull request that mixes
them with routine patches. Narrower groups go before it. `rstest-bdd` is one,
because those crates release in lockstep and Cargo counts a 0.x minor as a
major, which the catch-all leaves ungrouped. A catch-all may also carry
`applies-to: version-updates`, which is the default spelled out; every other
key narrows what the group takes. `exclude-patterns`, `dependency-type` and
`group-by` each carve a class of dependency out of the group, and
`applies-to: security-updates` leaves version updates ungrouped.

**Daily cadence.** `schedule.interval` is `daily` on every entry. A weekly
interval leaves a security fix unreviewed for a week, and with a seven-day
cooldown on top it is a fortnight before a patch is even proposed.

**Cargo strategies.** A `cargo` entry may set `versioning-strategy` to `auto` or
`lockfile-only`, or leave the key out. `auto` lets Dependabot choose;
`lockfile-only` updates the lock graph alone. The remaining strategies are
refused. No other ecosystem is judged on this key.

**Directories hold their manifests.** Every path an entry lists must exist and
hold the files that ecosystem reads: `Cargo.toml` for `cargo`, `pyproject.toml`
for `pip`, and both `package.json` and `bun.lock` for `bun`. A path a rename
left behind, or one holding only part of that set, leaves Dependabot watching a
directory with nothing in it, and it reports exactly that, which reads the same
as a repository with no updates. A declared path that is a glob is canon's to
expand and is not resolved here. The `github-actions` entry maps to no
manifest, because the files it reads are the workflow files themselves.

**Required ecosystems.** The repository runs updates for `cargo`, `pip`, `bun`
and `github-actions`, and each has an entry of its own. A configuration with no
`pip` entry satisfies every per-entry question vacuously, since there is no
entry left to ask, so the coverage reading is what notices an entry deleted
whole.

**No two entries share a directory.** Two entries of one ecosystem over one
path open two update streams for the same dependencies, and each bump arrives
twice. Entries of different ecosystems never contend.

**Labels, limits, and cooldowns.** Each entry carries `dependencies` and its
ecosystem name, keeps five pull requests open, and applies a cooldown before
proposing anything. A cooldown is what keeps a release from arriving in the
hour it is published, which is when a compromised or yanked release is most
likely to be taken. The `cargo`, `pip` and `bun` entries apply
`default-days: 7` and `semver-major-days: 14`; the `github-actions` entry
applies only the default, canon giving no reason for a major allowance of its
own.

The `bun` entry watches `/web-src`, the SolidJS gateway front-end, and reads
the text `bun.lock` committed there. Nothing else reaches that directory: the
`cargo` entry lists Rust manifests, and an npm-shaped entry would read a
lockfile the workspace does not have.

#### The Dependabot contract modules

| Module                    | Answers                                                          |
| ------------------------- | ---------------------------------------------------------------- |
| `dependabot_config.py`    | What the file says: its entries, directories, labels, and groups |
| `_dependabot_shape.py`    | What one entry's own shape must be: groups, cadence, strategy    |
| `_dependabot_coverage.py` | What the configuration covers, and the tree it points at         |
| `dependabot_estate.py`    | The values this repository's own configuration is held to        |

`dependabot_config.py` is the boundary. Its `read_dependabot` converts a file
that is missing, undecodable, not YAML, not a mapping, or not a mapping keyed
by text into a `SourceError` that names the path. Above it, every reading is
pure in the mapping it is handed and returns a list of fault messages rather
than raising on the first, so a contributor who breaks two things sees both in
one run. `dependabot_estate.py` names the entry points and the labels, limits,
and cooldowns each carries, so changing any of them is a change to that module
rather than to a test body.

`declared_directories` refuses a `directory` value, or an item in the
`directories` list, that is not text rather than dropping it. The list itself
is a list, and each item in it is a path. Skipping the invalid item would make
`directories: ["/", 42]` read as `["/"]`, so an entry declaring a malformed
path would satisfy every coverage and manifest reading as though it declared
one directory fewer. The path itself is normalized with `pathlib.PurePosixPath`
after its leading slashes are stripped, which also collapses repeated
separators that string trimming left in place. The strip is not redundant:
POSIX leaves a path beginning with exactly two slashes implementation-defined,
and `PurePosixPath` keeps both, so `//tests/e2e` would otherwise read as a
directory distinct from `/tests/e2e`.

The directory and manifest readings ask the filesystem two questions, and both
go through `is_directory` and `is_regular_file` in `_sources.py`. They give the
three answers the acquisition boundary gives, for the same reason: a path that
is absent or under a file is a definite no, while one that could not be
`stat`ed is a question that went unanswered, and `directory_faults` reports it
as a `SourceError` rather than as a configuration fault. Reading it as a
missing directory would send a contributor after a rename that never happened.
The answer matters here because the fault is otherwise silent: a path the
reading cannot see and one that holds no manifest both mean Dependabot watches
nothing, and neither produces a pull request to notice.

`dependabot_estate_test.py` applies the readings to this repository's own
configuration, which is correct. A reader that answered "no faults"
unconditionally would pass it for exactly that reason, so
`dependabot_reader_test.py` and `dependabot_coverage_test.py` drive the same
readings with documents written for the purpose, and
`dependabot_shape_property_test.py` holds the readings that are relations --
group order, coverage, duplication, and directory spelling -- to a generated
model. Each new reading belongs in all three: the estate case is what keeps
this repository honest, the written cases are what a failure names, and the
property is what covers the range a table cannot.

Run them with `make test-workflow-contracts`, which is also where the Python
packages are named: `uv run` provisions `pytest`, `PyYAML` and `Hypothesis` for
the duration of the run.

### What remains of the runner migration wave

The wave is nearly done. `code_style.yml` `format` and `clippy`, `test.yml`
`tests`, `telegram-tests`, `wasm-wit-compat` and `docker-build`, both
`coverage.yml` lanes and `codescene-coverage.yml` `coverage-check` are all
right-sized, each against a sampled peak and a warm wall time. The shapes and
the reasons are in the table under "Runner shape" above.

`docker-build` was previously excluded pending a Docker daemon and privilege
preflight. Shrinking a shape changes neither, and the job ran green at 605
seconds on `ubicloud-standard-4` with a 5,527 MiB peak, so the resize is
preflighted by measurement. The preflight now exists as the job's first step
after `ci-telemetry-start`, and with it the post-merge build on `main` moved to
`ubuntu-latest` (issue #844): a sampled post-merge run had used 10 minutes of
`ubicloud-standard-4` for an image nobody consumes. Branch pull requests keep
the Ubicloud shape and the roll-up.

The last slice, `e2e.yml`, moved on the same terms. Its `build` job compiles
the workspace under `--no-default-features --features libsql`, and the removed
`scripts/ci-resource-sampler.sh` measured 6,522 and 6,797 MiB on two cold runs,
which is 86% of the 7,940 MiB a `standard-2` presents, so it took `standard-4`:
no room for a bad day. Its `test` legs compile nothing, download the binary
`build` produced and drive it from Playwright, and peaked at 1,273 to 1,432 MiB
across nine legs, under a fifth of a `standard-2`, so they took the smaller
shape. No job now asks for `standard-8`.

The first run on the new shapes confirms the memory side and leaves the wall
time unsettled, which is worth stating plainly. `build` peaked at 5,746 MiB of
the 15,991 a `standard-4` presents, 36%, and its legs at 916 to 997 MiB of
7,940, 12%. It took 582 seconds against a warm `standard-8` history of 330, but
with a Rust cache hit rate of 12%: the run was the first on a new branch, so it
compiled what a warm run would have fetched. The two numbers are not
comparable, and the shape is confirmed on memory alone until a warm run on
`standard-4` exists. Its legs took 198 to 264 seconds against 120 to 216.

`release.yml` stays GitHub-hosted in full, and the reasoning is worth recording
because the file looks like the largest unmigrated slice in the estate. It has
never run: there has been no tag push, so there is no duration, no peak and no
cache behaviour to size anything against, and the recipe's first rule is that a
shape follows a measurement. Two of its seven jobs compile,
`build-local-artifacts` and `build-wasm-extensions`; the other five, `plan`,
`build-global-artifacts`, `host`, `update-registry-checksums` and `announce`,
install dist, assemble installers, upload and announce, which is API-bound work
that belongs on a free runner whatever happens to the rest. Of the two that
compile, only the `x86_64-unknown-linux-gnu` leg of `build-local-artifacts` is
a candidate: the macOS and Windows legs cannot move, and the
`aarch64-unknown-linux-gnu` leg would need an Arm shape this estate has not
reviewed. Its label is not editable here in any case. The runner comes from
`[workspace.metadata.dist.github-custom-runners]` in the root `Cargo.toml`,
where `x86_64-unknown-linux-gnu = "ubuntu-22.04"` would become the Ubicloud
label; `build-wasm-extensions` is a hand-added job kept alive by
`allow-dirty = ["ci"]`, so its label is editable in the file but is equally
unmeasured. A label change follows the scratch-worktree procedure above:
generate into a copy, inspect the diff, and preserve the hand-maintained jobs
and patches in the tracked workflow. Revisit all of this after the first
release run, with the durations that run produces.

The Apple legs come from the same mapping. `aarch64-apple-darwin` uses
`macos-15`, the arm64 image, and `x86_64-apple-darwin` keeps `macos-15-intel`;
both are standard GitHub-hosted images rather than larger runners. The
`macos-14` and `macos-14-arm64` images began deprecation on 6 July 2026 and
retire on 2 November 2026, with brownouts from 5 October
([actions/runner-images#13518][]). `macos-15-intel` is available until August
2027 ([actions/runner-images#13045][]); it is not the last x86_64 Actions
image, because `macos-26-intel` has been generally available since
26 February 2026 ([macos-26 changelog][]). The build-host label names the image
that compiles and packages the release; it does not set the deployment target
encoded in the binary, which comes from the toolchain and the SDK target.
Hosted validation proves that the native binaries build and package, that each
binary's encoded architecture matches its target triple, that its minimum
deployment version and SDK are recorded, and that the published checksums
verify. It does not prove that the binaries execute on older macOS versions,
are signed, or are notarized; those checks are outside the package-validation
acceptance criteria.

Two exclusions still stand:

- Any job that gains a `services:` block, because a service container's
  networking is a separate preflight.
- The Windows lanes, which stay GitHub-hosted permanently.

Escalate rather than improvise when a slice would change a required
status-check context, when a tool has no trusted binary distribution, or when a
cache's restore and save time exceeds the work it avoids.

## 6. Optional tools by workflow

These tools are not required for every contributor, but they are needed for
specific work:

- PostgreSQL 15 or newer with `pgvector` for work on the default
  feature set, integration tests, or coverage jobs that use the
  PostgreSQL-backed configuration.
- Docker for container builds, worker-mode changes,
  or Docker-based validation.
- Python 3.12 plus Playwright for work on `tests/e2e` or the end-to-end
  (E2E) coverage workflow.
- `cargo-llvm-cov` for local coverage work.

## 7. Linux and WSL setup

On Linux or WSL, install the required system packages first. The exact package
manager varies by distribution, but the important pieces are:

- `clang`
- `pkg-config`
- OpenSSL development headers
- `cmake`
- `gcc` and `g++`
- `jq`
- `make`

After the system packages are present, install the pinned toolchain and the
pinned `mold`, then the Rust-side tooling:

```bash
make install-build-tools
cargo install wasm-tools --locked
cargo install cargo-component --locked
cargo install cargo-nextest --locked
```

For local coverage support:

```bash
cargo install cargo-llvm-cov --locked
```

## 8. The development build standard

Every development, test, lint and typecheck build uses one standard: the
parallel `rustc` frontend (`-Zthreads=8`) and, on Linux, the pinned `mold`
linker, on the dated nightly in `rust-toolchain.toml`. The Cranelift code
generator is deliberately not part of it; see "Cranelift" below. It is the
estate's build standard (Concordat rule `rust-build-defaults`), and it is the
*default*: nothing needs to be selected, wrapped or opted into. Four kinds of
build deliberately do not take it, and this section says which and how each is
kept out.

### What a bare Cargo command does

`.cargo/config.toml` is the standard. Cargo discovers it by walking up from the
working directory, so `cargo build`, `cargo test`, `cargo check`,
`cargo clippy` and `cargo nextest` take it from any directory in the
repository, including the standalone crates under `tools-src/` and
`channels-src/`, which have their own workspaces but no configuration of their
own.

```toml
[build]
rustflags = ["-Zthreads=8"]

[target.'cfg(target_os = "linux")']
rustflags = ["-Zthreads=8", "-Clink-arg=-fuse-ld=mold"]

[target.x86_64-unknown-linux-gnu]
linker = "clang"

[target.aarch64-unknown-linux-gnu]
linker = "clang"
```

Cargo selects one `rustflags` source rather than merging them, and every
matching `[target.*]` table is joined and replaces `[build]` outright. That is
why `-Zthreads=8` is written in both the `[build]` table and the Linux table,
and why the `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` tables
carry a linker but no `rustflags`: a second table with its own flags would be
one more place to forget the frontend flag. `-fuse-ld=mold` is a
compiler-driver flag, so both Linux triples select `clang`, which understands
it on every runner; a `cfg(...)` table cannot set `linker`, which is why the
triple tables exist at all.

The `[env]` table at the top of the file is unrelated to the standard. It holds
the embedded PostgreSQL settings the tests read; see "Configuration lives in
`.cargo/config.toml`" in section 5.

The mold flag is scoped to Linux and the frontend flag is not, because `mold`
ships for Linux alone and the frontend is part of every nightly. The file names
no codegen backend.

### What Make adds

The Makefile does not restate the flags: no standard-preserving gate recipe
assigns `RUSTFLAGS`. An assigned `RUSTFLAGS` replaces every `rustflags` source
in the configuration, so a gate that set it to deny warnings would silently
lose the frontend and linker. The gates deny warnings through Clippy's own
`-- -D warnings`. A caller who exports `RUSTFLAGS` has chosen to replace the
standard, for bare Cargo and Make alike.

What Make does add:

- `make check-build-tools` runs before every `build`, `typecheck`, `lint-*`
  and `test-*` target. On every platform it verifies that the pinned toolchain
  is installed with every component and target listed in `rust-toolchain.toml`.
  On Linux it also verifies that `clang` and `mold` are present, and that
  `mold` on `PATH` reports exactly the version in `tools/mold/VERSION`. A
  missing or drifted tool stops the run with the command that fixes it; there
  is no fallback to a slower or different build.
- `make install-build-tools` installs the pinned `mold` release and the pinned
  rustup toolchain with its components and targets. It verifies `mold` against
  `tools/mold/SHA256SUMS` and installs it under `BUILD_TOOLS_PREFIX`, which
  defaults to `$HOME/.local`. It does not install `clang`; on Linux, install
  that system prerequisite with a system package manager. The Makefile prepends
  `${BUILD_TOOLS_PREFIX}/bin` to `PATH` for its recipes, so the pinned `mold`
  wins over a distribution copy for both the check and `-fuse-ld=mold`. Under
  CI it also appends that directory to `GITHUB_PATH` for steps that call Cargo
  directly. The Makefile's `PATH` change is recipe-local; a shell running bare
  Cargo commands must add `${BUILD_TOOLS_PREFIX}/bin` to its own `PATH`.
- `make build` builds every target of the workspace with the test features,
  under the standard.
- The two routes that must exclude the standard assign `RUSTFLAGS` on purpose.
  `RELEASE_RUSTFLAGS` (`RUSTFLAGS="${RUSTFLAGS-}"`) is in front of
  `cargo install` and the release WASM build, and Whitaker's recipes assign the
  literal `RUSTFLAGS="-D warnings"`. A caller's own `RUSTFLAGS` survives the
  first; the second is a literal.

Both scripts are tested against stub tools in a sandbox
(`tests/workflow_contracts/build_tools_scripts_test.py`): a missing or drifted
`mold`, a missing component or target, an unlisted or mismatched checksum, a
failed download and a failed toolchain install each fail, and none installs
anything before its digest verifies.

### Installed components and tools

The pin installs `rustfmt`, `clippy`, `rust-analyzer`, `llvm-tools-preview` and
the `wasm32-wasip2` target. `llvm-tools-preview` is what coverage needs.
Installed tooling need not be active in every job: the coverage jobs install
`mold` through `make install-build-tools` and then exclude it from their flags.

### Clippy changes at string boundaries

The pinned Clippy adds `try_from_instead_of_from_str` and `unnecessary_box_pin`;
`make lint` denies both. The parser changes below preserve the accepted
strings and error types. Use `.parse::<Type>()` at these boundaries;
`SandboxMode` retains `TryFrom<&str>` for compatibility.

| Type               | Accepted strings                               | Parse error             |
| ------------------ | ---------------------------------------------- | ----------------------- |
| `SandboxMode`      | `worker`, `claude_code`                        | `SandboxModeParseError` |
| `SandboxJobStatus` | `creating`, `running`, `failed`, `interrupted` | `String`                |
| `HttpsUrl`         | A valid HTTPS URL with a host                  | `ToolError`             |

The two `unnecessary_box_pin` fixes are confined to tests: those futures and
streams are pinned locally with `std::pin::pin!` instead of allocating a `Box`.
The `SandboxMode` public integration test checks both variants and the
invalid-value error; the private status parser has the same value and error
coverage in its owning module.

### Build routing

Table 2. How each kind of build is routed.

| Build                                                                               | Frontend and linker flags            | Backend                                     | How the route is kept                                            |
| ----------------------------------------------------------------------------------- | ------------------------------------ | ------------------------------------------- | ---------------------------------------------------------------- |
| Bare Cargo, `make build`, typecheck, lint                                           | `-Zthreads=8`; `mold` on Linux       | LLVM                                        | `.cargo/config.toml`, preflighted by `make check-build-tools`    |
| `make test-*`                                                                       | as above                             | LLVM                                        | as above                                                         |
| Coverage (`cargo llvm-cov`, `generate-coverage`)                                    | none; the instrumentation flags only | LLVM                                        | step `RUSTFLAGS: ''`                                             |
| Release and packaging (`dist`, `cargo install`, release WASM, `scripts/build-*.sh`) | none                                 | LLVM (the release profile names no backend) | `RUSTFLAGS` assigned (empty by default)                          |
| Docker images                                                                       | none                                 | LLVM                                        | `.dockerignore` excludes `.cargo/` and `rust-toolchain.toml`     |
| Whitaker                                                                            | none; `-D warnings` only             | LLVM                                        | literal `RUSTFLAGS="-D warnings"` in the recipe                  |
| MSRV check (`test.yml` `msrv`)                                                      | none; the configuration is removed   | LLVM on stable                              | `rm .cargo/config.toml rust-toolchain.toml` before `cargo check` |

Coverage, release, and Whitaker routes use explicit `RUSTFLAGS` assignments,
which displace the configured `rustflags`. The MSRV job removes both Cargo
configuration files, while `.dockerignore` excludes them from Docker build
contexts. `tests/workflow_contracts/build_standard_make_test.py` evaluates
every Cargo and Whitaker line the Makefile emits
(`make --dry-run CARGO=probe-cargo`) and checks the matrix;
`build_standard_workflows_test.py` does the same for the workflows. Each judge
is also run against mutated copies and must reject them.

The Hypothesis properties are bounded checks of these Python inspectors, not
proofs of Cargo or GitHub Actions semantics. The Cargo model covers the
checked-in build and target tables plus a supplied `RUSTFLAGS` value; it does
not cover `CARGO_ENCODED_RUSTFLAGS`, layered Cargo configuration, arbitrary
`cfg` expressions, or Cargo's ordering for multiple matching target tables.
Routing examples provide fixed expectations for supported command forms; the
generated routing comparisons remain helper-level checks. A workflow job may
skip the build-tools installation only when a standalone, non-skippable `rm`
removes `.cargo/config.toml` before its first compile.

Docker images use the stable `rust:` base images specified by their Dockerfiles
and do not use the nightly toolchain or the development standard.
`.dockerignore` excludes `.cargo/` and `rust-toolchain.toml`, and both
Dockerfiles copy an explicit list of paths, so neither file reaches the build.

### Cranelift

**Exception: Cranelift is not the development backend for this repository.**
The estate standard (`rust-build-defaults` BD-004) makes Cranelift the
development default where the repository's own suite passes under it, and asks
a repository whose build or suite fails under it to record the failure here.
This is axinite's own evidence, reproduced on this repository's workspace; it
is not netsuke's exception copied across. The train supervisor approved the
exception on 2026-10-22.

The standalone `tests/probes/cranelift-unwind/` crate, its Make targets and the
contracts that pinned them were removed on 2026-11-13: they checked the
toolchain, not the product. The 2026-10-22 evidence rested on them, so the
decision now rests on the measurement below.

- **Toolchain and target.** `nightly-2026-10-16` with
  `rustc-codegen-cranelift-x86_64-unknown-linux-gnu`, on
  `x86_64-unknown-linux-gnu`, measured on 2026-11-13. Nothing was measured on
  macOS or Windows.
- **LLVM control.**
  `cargo nextest run --workspace --features test-helpers,embedded-postgres --no-fail-fast`
  (the command behind `make test-workspace`, with the GitHub tool's WASM
  artefact built first) ran 4530 tests; all passed (12 skipped). The doctests,
  run separately with
  `cargo test --workspace --doc --features test-helpers,embedded-postgres`,
  passed.
- **Cranelift.** The same two commands with
  `CARGO_UNSTABLE_CODEGEN_BACKEND=true`,
  `CARGO_PROFILE_DEV_CODEGEN_BACKEND=cranelift` and
  `CARGO_PROFILE_TEST_CODEGEN_BACKEND=cranelift` do not build: `wasmtime` fails
  to compile with
  `error: asm! and global_asm! sym operands are not yet supported`. So no
  workspace test ran, and the unwinding question is untested until that
  compiles.
- **Repository tests that need unwinding.**
  `test_select_active_skills_returns_empty_when_registry_lock_is_poisoned`
  (`src/agent/dispatcher/tests/skills.rs`, which panics in a spawned thread to
  poison a lock) is a genuine unwinding case. The former `catch_unwind`
  assertion helpers in `tests/support_unit_tests/assertions_tests.rs` and
  `src/workspace/search_cosine_tests.rs` now use
  `#[should_panic(expected = "…")]` or a plain assertion. That removes the
  explicit `catch_unwind` calls, not the harness's own panic handling: libtest
  still observes a `#[should_panic]` panic itself, which the Cranelift
  component handled in mapsplice's suite (the pilot conversion). Ordinary
  in-process libtest therefore still depends on unwinding in general; running
  tests with the abort strategy is separate experimental support that this
  repository does not use. `expected` matches a substring of the panic message,
  not the whole message.
- **Tracking.** Issue #461 revisits this in six months (April 2027), as well
  as on the triggers below.
- **Revisit when** `wasmtime` compiles under the pinned nightly's Cranelift and
  the repository's `make test` passes with both development and test profiles
  selecting Cranelift, or when a Dependabot toolchain bump changes that
  evidence. A bump pull request is where to re-measure: set the profile keys on
  the pull request, run `make test`, and adopt the backend if it passes by
  removing this exception and adding the keys, the
  `rustc-codegen-cranelift-x86_64-unknown-linux-gnu` component and a contract
  for them together. The estate's audit accepts either state and rejects an
  exception that names an older toolchain than the pin, so each bump of
  `channel` needs a line here saying whether it was measured.

A contract (`build_standard_config_test.py`) holds the configuration and this
exception in agreement: while the exception stands, no Cargo profile and no
`rustflags` source may select Cranelift. Whitaker and coverage need nothing
extra for this: neither sees a backend key.

### Toolchain policy

The repository builds on one dated nightly, `rust-toolchain.toml`'s `channel`,
and rustup follows that file in every directory of the checkout. The pin is
exact (Concordat RT-022): a floating `stable` or `nightly` would change the
build without a commit and leave Dependabot nothing to move.

- **Why a nightly.** The standard's parallel frontend (`-Zthreads=8`) is
  nightly-only. Issue #396 asked whether stable is the right toolchain for
  development; the answer is that it is not, and the earlier proposal to pin
  stable `1.99.0` (#427) could not carry either flag.
- **Who moves it.** Dependabot's `rust-toolchain` ecosystem raises a weekly
  (Thursday, 09:00 UTC) minor-and-patch pull request for `/`; merge it only
  when its date is a Thursday and CI is green. The estate's audit requires a
  dated nightly to be at most 56 days old, so a stale pin is a finding rather
  than a preference. A bump is an ordinary pull request: the suite must pass on
  the new date, and `make install-build-tools` installs it. Update the
  date-stamped `baseline-rust-file` value in both
  `.github/workflows/coverage.yml` and
  `.github/workflows/codescene-coverage.yml`, plus the expected values in
  `tests/workflow_contracts/coverage_parity_test.py` and
  `tests/workflow_contracts/codescene_coverage_test.py`, in the same pull
  request. The main-owned coverage publisher writes that baseline only after
  the bump reaches `main`.
- **Every job follows the pin.** `setup-rust` is called without a `toolchain`
  input, so it installs what the file names, with its components and target.
  Jobs that never call `setup-rust` (the formatter, both audits, the Windows
  lanes, release orchestration) run
  `rustup toolchain install --profile minimal`, which does the same.
  `dtolnay/rust-toolchain` is gone, and a contract rejects its return and any
  second dated nightly in a workflow.
- **The stable promise stays.** `rust-version = "1.95"` is the declared MSRV of
  the root package and of every workspace member; `crates/ambient-fs` used to
  say `1.93` and now agrees, because it is unpublished (`publish = false`), the
  one CI job checks the whole workspace on one compiler, and a second floor
  would need a second job to be honest. The `msrv` job in `test.yml` installs
  stable `1.95` through `setup-rust`'s `toolchain` input, removes the
  nightly-only `.cargo/config.toml` and `rust-toolchain.toml` from its
  throwaway checkout, and runs `cargo check --workspace --all-targets`. It runs
  no tests, as the estate's cost rule for an MSRV check says. A contract holds
  the job's toolchain equal to the declared `rust-version`, so raising one
  without the other fails.
- **Release artefacts** (the `dist` builds and the WASM extension bundles) are
  built on the pinned nightly, so that what CI tests is what ships, with the
  standard excluded as the routing table says. Docker images use the stable
  `rust:` base images specified by their Dockerfiles and do not use the nightly
  toolchain or the development standard.

`release-package-validation.yml` checks release-input pull requests without a
release tag. It checks out the candidate's exact SHA, takes all five native
targets from `dist plan`, and builds their local artefacts with empty
`RUSTFLAGS`. The global job checks that every local manifest and package
arrived before building installers and verifying the combined checksums.
Workflow artefacts retain the packages, manifests, logs and tool identities;
the workflow has read-only repository permission and creates no release. It can
also be dispatched manually once it is present on the default branch.

The local build job records Apple evidence after the checksum check: `sw_vers`,
`uname -m`, the Rust host, `xcodebuild -version`, the selected developer
directory, and the SDK version and path. For each packaged executable it also
records `lipo -archs` and its deployment-target load command, and fails when
the architecture disagrees with the target: `arm64` for `aarch64-apple-darwin`,
`x86_64` for `x86_64-apple-darwin`. arm64 binaries encode that target in
`LC_BUILD_VERSION` (`minos` and `sdk`), while the x86_64 linker still emits the
older `LC_VERSION_MIN_MACOSX` (`version` reported as `minos`, plus `sdk`) for
targets that predate the newer command; the step understands both and fails if
neither yields a minimum version and SDK. A manual dispatch must select a ref
that points at the candidate commit, and the operator must confirm that commit
in `validation-context.txt` before trusting the evidence. Checksums prove
package integrity only; they do not prove signing, notarization or runtime
behaviour on any macOS version.

### Provisioning the build tools in CI

A job that compiles on Linux installs the pinned tools before its first
compile, in an unconditional step with no `continue-on-error`:

```yaml
      - name: Install build tools
        run: make install-build-tools
```

Jobs that call `setup-rust` put it directly after that step, so rustup finds
the toolchain already installed and the script only adds `mold`. Jobs that do
not (the compile-contract jobs) use it as their toolchain step too. The
mutation caller runs it in its `setup-commands` before anything builds.

`tests/workflow_contracts/build_standard_workflows_test.py` derives the jobs
that need it from what they run. A step compiles when it runs `cargo build`,
`check`, `clippy`, `test`, `nextest` or `llvm-cov`, runs
`./scripts/build-wasm-extensions.sh`, calls the `generate-coverage` action, or
runs a `make` target whose evaluated recipe (`make --dry-run`) reaches Cargo.
Runner forms are read in all their shapes: a label, a list, a mapping, a
`${{ }}` chain, and a reusable-workflow caller. A job that compiles and neither
installs first nor removes the configuration fails, and so does a new job that
compiles without installing, so adding a Linux suite job without the step is
caught. The `msrv` job is the one exemption, by removal. The Windows lanes need
none: `mold` is Linux-only and they call `rustup` directly.

The coverage jobs install the tools too, although coverage excludes `mold` from
its flags: they still run the same suite and the same Make preflights, and a
tool that is installed but inactive costs a download. They then exclude the
standard through each coverage step's `RUSTFLAGS: ''`, which displaces the
rustflags tables while cargo-llvm-cov adds its instrumentation. It is
step-level on purpose: set at job level it would also reach unrelated Cargo
steps such as the tool probes, which the estate's `BD-009` reads as gate builds
that dropped the standard.

### Changing the standard

A change to a flag, a recipe that assigns `RUSTFLAGS` or a workflow's toolchain
handling touches several files that must agree. Edit the configuration, the
routes in Table 2 and the contracts in
`tests/workflow_contracts/build_standard_*_test.py` together, then run
`make test-workflow-contracts`. To check a route by hand, `cargo build -v`
prints the exact `rustc` command, and `readelf -p .comment` on a binary names
the linker that produced it (`mold 2.41.0` on a development build).

### Ed25519 dependency security

Discord webhook verification uses `ed25519-dalek 3.0` with its `alloc` feature;
version 3 removed the earlier `std` feature. The root and fuzz lockfiles resolve
`curve25519-dalek 5.1.0`, which fixes
[RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620). The
earlier 4.1.3 release could select its affected AVX-512 backend at runtime when
built with nightly, so the development toolchain makes this upgrade relevant
even without explicit backend flags. See the
[upstream analysis](https://github.com/dalek-cryptography/curve25519-dalek/issues/934).

Keep both lockfiles on a patched release when updating this dependency; the
fuzz package has an independent workspace and lockfile. Run `make audit` as
well as the ordinary gates. The Discord signature tests include a fixed
OpenSSL-generated signature, plus altered body and fresh-timestamp cases, so
interoperability is checked independently of Dalek's signer. These application
tests complement the upstream arithmetic fix; they do not claim exhaustive
coverage of every CPU backend.

`make audit` ignores RUSTSEC-2026-0371, which marks `zbus_names` unmaintained.
The crate is pulled in only by the Linux D-Bus credential-store path (`zbus` →
`secret-service`), no patched release exists, and it is not on the
endpoint-setup path. Removing the exception therefore means dropping that
integration; revisit it when `zbus_names` is replaced.

## 9. Repository bootstrap

From the repository root:

```bash
git branch --show-current
make check-fmt
make typecheck
make lint
make test
```

The aggregate `make test` runs the workspace, GitHub tool, libSQL TLS
transport, and standalone Cranelift probe suites. `make lint` covers the
workspace, GitHub tool, and probe; the TLS transport has a separate strict lint
target, `make lint-libsql-transport`, which also runs in its CI lane.

The current `Makefile` also includes:

- `make build-github-tool-wasm` to build the GitHub WASM tool used by
  schema and metadata tests.
- `make test-matrix` to run the broader host test combinations.
- `make test-libsql-transport` to run the private TLS transport's unit,
  example, and doctest suites. Its doctests run with all features, default
  features, and the reduced native-certificate feature set.
- `make test-cargo` and `make test-matrix-cargo` to keep the old
  `cargo test` path available when a harness comparison is needed for the root
  crate.
- `./scripts/build-wasm-extensions.sh --channels` to rebuild all
  registered channels into the shared `target/wasm-extensions/` cache.
- `make clean` to remove Cargo build outputs for the root crate and the
  GitHub tool crate.

The Makefile resolves an unset, empty, or whitespace-only `CARGO` with
`command -v cargo`, falling back to `~/.cargo/bin/cargo` when Cargo is not on
`$PATH`. A non-empty caller override is preserved. `NEXTEST` defaults to the
same resolved Cargo executable, quoted as one shell argument, so both variables
consistently use the same Cargo binary. Override them by setting `CARGO` or
`NEXTEST` in the environment before invoking `make`. `CARGO_AUDIT` remains a
caller-supplied full-command override. When it is unset, the Makefile invokes
the resolved Cargo executable with `CARGO_AUDIT_SUBCOMMAND`, which defaults to
`audit`; set that variable to change only the audit subcommand.

### YAML and workflow linting

`make lint` runs `make yamllint`, which lints every tracked YAML file strictly,
and `make actionlint`. `.yamllint.yml` extends the estate base in
`.yamllint-estate.yml`. CI installs both tools with the shared
`install-yaml-lint` action.

### The runner switch

Setting the repository variable `UBICLOUD_RUNNERS` to `off` moves every
Ubicloud job to a GitHub-hosted runner. Unset, jobs stay on Ubicloud.

### Whitaker linting

`make lint` runs both `make lint-clippy` and `make lint-whitaker`. The latter
uses the Whitaker Dylint suite, so install `whitaker-installer` before running
the complete lint gate. Release 0.4.1 is published on GitHub and not on
crates.io, so take the local installer from
<https://github.com/leynos/whitaker/releases/tag/v0.4.1>. To install from
crates.io instead, take the newest version published there. When
`cargo-binstall` is available, use:

```bash
cargo binstall --no-confirm --locked whitaker-installer
```

Otherwise, build it:

```bash
cargo install --locked whitaker-installer
```

Run `whitaker-installer` once after installation to provision the suite, then
run `make lint` or `make lint-whitaker`. CI installs Whitaker through the shared
`install-whitaker` action, which pins the installer release that goes with its
commit.

Cognitive complexity is gated by Whitaker, not by Clippy. Clippy's
`cognitive_complexity` scores code after macro expansion, so it counts
branching a macro generated, and neither `Cargo.toml` nor `clippy.toml` enables
it. Whitaker's experimental `macro_aware_cognitive_complexity` gates it, and
`dylint.toml` opts in with the `experimental` key in its `[whitaker]` table.
The ceiling was a ratchet that fell as functions were refactored;
`max_complexity` now sits at CodeScene's ceiling of 9, so no function may score
higher. Fix a finding by extracting named helpers, never by raising the
threshold. A Whitaker suite installed before the lint existed does not register
it and silently leaves the gate inactive, so rerun `whitaker-installer` to
refresh the suite after updating a checkout. The installer version pin does not
choose the suite, which follows the default branch.

## 10. Integration test fixture wiring

Integration test harnesses should load fixture-only helpers at the harness
boundary, instead of routing them through the shared `tests/support` facade.

For example, `tests/e2e_traces.rs` wires fixture helpers like this:

```rust
#[path = "support/fixtures.rs"]
mod fixtures;
```

Use `#[path]` when a helper module belongs to one integration harness, or to a
small subset of harnesses, and including it through `tests/support/mod.rs`
would cause unrelated test binaries to compile dead code. This keeps the
compiled module graph honest and avoids reintroducing lint-suppression
scaffolding for selectively used helper items.

Follow these rules when wiring fixtures into integration tests:

- Place harness-specific fixture helpers under `tests/support/` so they
  stay near the rest of the shared test support code, even when a single
  harness owns the module.
- Declare the `#[path = "support/<file>.rs"] mod <name>;` include in the
  top-level harness file such as `tests/e2e_traces.rs`, not in nested test
  modules.
- Import those helpers through `crate::<name>` inside the harness's
  submodules, so the harness boundary remains the only place that wires the
  file into the test binary.
- Keep visibility narrow. Expose only the constants and functions the
  harness submodules actually consume, and prefer private internal constants
  when a value exists only to support a helper function.
- Leave a short comment near the `#[path]` declaration when the reason
  is non-obvious, especially when the module could otherwise be mistaken for a
  candidate for the shared `support` facade.

### CleanupGuard restructuring

`CleanupGuard` now lives in its own `tests/support/cleanup_guard.rs` module
instead of being defined inside `tests/support/cleanup.rs`, so its
implementation can be compiled independently of the directory-setup helpers.
Harness-specific support roots include it only when they exercise filesystem
cleanup; currently, `tests/support/e2e_traces.rs` compiles the full cleanup
helpers, while `tests/support/support_unit.rs` wires `cleanup_guard.rs`
directly as its crate-local `cleanup` module.

Harnesses that do not perform filesystem cleanup no longer compile
`cleanup_guard.rs` at all. That narrower wiring eliminated the five per-item
`#[allow(dead_code)]` attributes that were previously required on `PathKind`,
`CleanupGuard`, `CleanupGuard::file`, `CleanupGuard::dir`, and
`setup_test_dir`, without replacing them with a module-level suppression.

`setup_test_dir_with_suffix` in `tests/support/cleanup.rs` still accepts a
`&Path` and returns a `String` because the trace fixtures that call it
serialize the resulting directory into JSON tool arguments. Prefer `PathBuf`
for new filesystem-facing helpers unless the caller needs a UTF-8 string
boundary for fixture data or protocol payloads.

Maintenance note: if multiple integration harnesses genuinely need the same
fixture helper, first confirm that the helper is shared in real use, then place
it in a dedicated shared support root and wire it through harness-local
`#[path = "support/<domain>.rs"] mod support;`. Do not recreate
`tests/support/mod.rs` as a global facade.

## 11. Tools-and-config harness support

`tests/support/tools_and_config.rs` is a harness-specific support root for the
`tools_and_config` integration binary. Keeping that entrypoint separate from
the broader `tests/support/` graph means the harness only compiles the helpers
it requires, which keeps the support surface honest and avoids dead-code lint
suppression.

The `trace_llm` facade in that module provides a narrowed one-import surface
for language model (LLM) trace helpers. It exports
`trace_types::{LlmTrace, TraceExpects}` publicly for test consumers, while
`trace_json_patch::patch_json_value` is exposed as crate-local `pub(crate)` for
integration-test fixture helpers. The patch helper is not part of the public
API, so JSON patch rewrites stay limited to the test crate modules that
actually use them.

The same support root also exposes three `testing_wasm` helpers with restricted
`pub(crate)` visibility for harness-internal use:

- `github_tool_source_dir` resolves the GitHub tool source tree used by
  schema and metadata tests.
- `github_wasm_artifact` exposes the built WASM artefact for tool-loading
  and compatibility checks.
- `metadata_test_runtime` constructs runtime metadata needed when tests
  exercise the tools-and-config harness against that artefact.

These helpers are not exported for external crates. Their narrow visibility
keeps integration-test fixture helpers limited to the harness submodules that
actually use them.

## 12. Support-unit harness support

`tests/support/support_unit.rs` is a harness-specific support root for
`tests/support_unit_tests.rs`. It exists so support-module unit tests run
exactly once, against the same compiled symbols used by other harnesses,
without duplicating the test code across every `e2e_*.rs` binary.

The root wires these public modules via `#[path]`: `assertions`, `cleanup`,
`instrumented_llm`, `metrics`, `test_channel`, `test_rig`, `trace_llm`,
`trace_test_files`, and `trace_types`. It also wires `trace_json_patch` and
`trace_provider` privately for harness-internal use because they are
implementation details consumed by the public trace helpers.

The `cleanup` module is deliberately backed by `tests/support/cleanup_guard.rs`
rather than the broader `tests/support/cleanup.rs` helper set. The support-unit
tests exercise the guard contract directly, so compiling only the guard keeps
the harness focused and avoids dead-code suppressions for directory setup
helpers it does not use.

When the `libsql` feature is enabled, the root also defines boxed-future type
aliases and private wrapper functions for `TestRig` and `TraceLlm` async APIs.
The `const _:` assertions at the bottom of the module compile those signatures
without exporting the wrappers as test helpers.

## 13. E2E-traces harness support

`tests/support/e2e_traces.rs` is a harness-specific support root for
`tests/e2e_traces.rs`. The binary also wires `tests/support/fixtures.rs`
directly at its top level because fixture path constants are local to this
harness.

The support root wires these public modules via `#[path]`: `assertions`,
`cleanup`, `instrumented_llm`, `metrics`, `test_channel`, `test_rig`,
`trace_llm`, and `trace_types`. It exposes `routines` publicly only when the
`libsql` feature is enabled, matching the feature-gated routine tests.
`trace_json_patch` and `trace_provider` remain private implementation modules
behind the trace facade. With the `libsql` feature enabled, the root also
re-exports `test_rig::helpers::run_recorded_trace`.

Under the same feature gate, the root defines boxed-future type aliases and
private adapter functions that back `const _:` compile-time assertions on
selected `TestRig`, `TraceLlm`, and `LlmTrace` API signatures.

This root stays separate from `tests/support/mod.rs` because the E2E trace
binary is the broad replay harness: it needs cleanup, recorded trace loading,
instrumented LLMs, metrics, routines, and channel capture, while many other
integration binaries need none of that graph. Keeping the graph harness-local
prevents unrelated test binaries from compiling replay helpers just to share an
import path.

## 14. Channels harness support

`tests/support/channels.rs` is a harness-specific support root for the
`tests/channels.rs` integration binary. It wires `tests/support/telegram.rs` as
a single public `telegram` module via `#[path]` for channel tests that cover
Telegram authentication behaviour.

The root remains separate from `tests/support/mod.rs` because the Telegram
fixtures are channel-harness details, not general test support. Keeping them
behind the `channels` binary boundary avoids compiling Telegram-specific helper
code into unrelated integration binaries.

## 15. Infrastructure harness support

`tests/support/infrastructure.rs` is a harness-specific support root for
`tests/infrastructure.rs`. It wires `tests/support/webhook_common.rs` as a
public `webhook_helpers` module via `#[path]`, so infrastructure tests can
reuse common webhook primitives without depending on the full webhook-server
harness helper graph.

`tests/support/webhook.rs` is the harness-specific support root for the
`webhook_server` integration binary. It wires
`tests/support/webhook_helpers.rs` publicly for webhook-server tests and keeps
`tests/support/webhook_common.rs` private for the shared route and client
primitives used by those helpers.

`tests/support/webhook_common.rs` intentionally remains a small shared helper
module rather than a root. It provides `health_routes()`, which builds an Axum
router with a `GET /health` endpoint, and `test_http_client()`, which
constructs a `reqwest::Client` with a 2-second timeout. The `webhook_server`
harness consumes those helpers through `webhook.rs`, while the `infrastructure`
harness consumes them through `infrastructure.rs` under the local
`webhook_helpers` name.

This root exists separately from `tests/support/mod.rs` because the
infrastructure binary only needs the small shared webhook helper surface. It
must not compile the `webhook_server`-specific startup fixture module, and it
should not promote those helpers into the shared facade merely because two
webhook-adjacent harnesses use the same health route. The `webhook_server` root
is also harness-local because its startup helpers belong to that binary's
listener lifecycle tests, not to general integration-test setup.

## 16. Trace-LLM harness support

`tests/support/trace_llm_harness.rs` is an unused legacy support root kept in
case the standalone `tests/trace_llm_tests.rs` harness is restored. The current
trace LLM tests run through `tests/support_unit_tests.rs` via
`tests/support/support_unit.rs`, so no active test binary wires this root
today. If restored, it wires `trace_llm` and `trace_types` publicly via
`#[path]`, mapped to `trace_llm.rs` and `trace_types.rs`, for trace contract
tests. It keeps `trace_json_patch` and `trace_provider` private behind the
trace facade.

The root exists separately from `tests/support/mod.rs` because trace LLM
contract tests need the trace parser and provider internals without the broader
E2E test rig, channel capture, cleanup helpers, or metrics graph. The same
boundary keeps trace JSON patching and LLM trace recording types such as
`TraceResponse`, `TraceStep`, and `TraceToolCall` crate-local to the tests that
exercise the trace facade.

## 17. Configuration snapshots with EnvContext

The configuration system now supports an explicit snapshot model through
`crate::config::EnvContext`. Use it whenever a caller already knows the exact
environment inputs that should participate in config resolution.

The intended call pattern is:

1. Capture ambient inputs once at the application boundary with
   `EnvContext::capture_ambient()`.
2. Optionally inject secret overlays into that snapshot with
   `inject_llm_keys_into_context(...)` and
   `inject_os_credentials_into_context(...)`.
3. Build config through `Config::from_context(...)` or
   `Config::from_context_with_toml(...)`.

This keeps environment-backed resolution deterministic because the policy layer
reads from an explicit snapshot instead of touching ambient process state while
it resolves individual sub-configs. The provider registry and the OS keychain
are the remaining fixed side inputs, described below.

Each loader has a snapshot-taking form and an ambient form. Prefer the
snapshot-taking form in tests, pure setup code, and any flow that already owns
a stable input snapshot; use the ambient form only when the caller genuinely
wants it to do the capture work.

- `Config::from_context(ctx, settings)` resolves the supplied settings and
  takes every environment input from `ctx`. It reads neither `settings.json`
  nor a TOML overlay, but resolution is not free of side inputs: the LLM
  resolver loads the provider registry (compiled-in defaults plus
  `~/.axinite/providers.json` when present), and the secrets resolver probes
  the OS keychain when `SECRETS_MASTER_KEY` is absent from the snapshot.
  `Config::from_context_with_optional_toml(ctx, settings, toml_path)` adds the
  TOML overlay: `Some(path)` merges that file and treats a missing explicit
  file as an error, while `None` merges `<base_dir>/config.toml` when it
  exists, where `base_dir` comes from the snapshot. The `None` case is what
  keeps startup consistent with the reload path, which also applies the default
  overlay.
- `Config::from_env_from_context(ctx)` is the snapshot-taking form of
  `Config::from_env()`. It loads `settings.json` from `ctx.axinite_base_dir()`,
  propagates an unreadable or malformed file as `ConfigError`, applies the
  default `config.toml` overlay, and resolves the result from `ctx`. Use it at
  reload boundaries that already own a current snapshot.
- `Config::from_db_from_context(store, user_id, ctx)` and
  `Config::from_db_from_context_with_toml(store, user_id, ctx, toml_path)` are
  the snapshot-taking forms of `Config::from_db*`. They read the settings table
  for `user_id`, fall back to `Settings::default()` with a warning when that
  read fails, merge the TOML overlay as above, and resolve from `ctx`.
- The ambient `Config::from_env*` and `Config::from_db*` forms capture process
  env and bootstrap overlays themselves and are intended for early startup
  paths that own the capture.

For tests, prefer the helpers in `src/testing/test_utils.rs` or
`Config::for_testing(...)` instead of mutating `std::env`. That keeps tests
independent of host machine secrets, keychains, and shell state.

### Settings file loading contract

`Settings::load()` and `Settings::load_from(path)` return
`Result<Settings, SettingsError>`:

- A missing file yields `Settings::default()`, so a first run needs no
  configuration.
- An existing file that cannot be read yields `SettingsError::Read`.
- An existing file whose contents are not valid JSON yields
  `SettingsError::Parse`.

Callers that treat an unreadable or malformed `settings.json` as fatal must
propagate the error. Do not fall back to defaults silently: `Settings::load`
only substitutes defaults for a genuinely absent file. The operator-facing
behaviour is described in the [user's guide](users-guide.md#settings-file).

### Environment policy

The process environment is a global resource. Capture it once at the
composition boundary and pass an `EnvContext` snapshot through the application.
Production code and in-process tests must not read or mutate process state
directly.

`clippy.toml` enforces this with `clippy::disallowed_methods`:

- `std::env::var`, `std::env::var_os`, `std::env::vars`, and
  `std::env::vars_os` — inject an environment reader instead.
- `std::env::set_var` and `std::env::remove_var` — use a stub environment in
  tests instead.
- `std::env::set_current_dir` — inject a base-directory seam; confine working
  directory changes to `Command::current_dir`.
- `dotenvy::var`, `dotenvy::vars`, `dotenvy::dotenv`,
  `dotenvy::dotenv_override`, `dotenvy::from_path`,
  `dotenvy::from_path_override`, `dotenvy::from_filename`,
  `dotenvy::from_filename_override`, `dotenvy::from_read`, and
  `dotenvy::from_read_override` — use `EnvContext` instead of mutating the
  process environment.

A scoped `#[expect(clippy::disallowed_methods, reason = "...")]` is permitted
in two cases, and the reason must say which one applies:

- **Owning boundary.** A component that must read the process environment
  because that is its job keeps a permanent, reasoned exception. The ambient
  capture in `src/config/context.rs` (`capture_ambient_inputs`) is the sole
  sanctioned process-environment read; every other component receives the
  resulting `EnvContext`. A Cargo build script (`build.rs`) reads `CARGO_*` and
  `OUT_DIR` because Cargo supplies build inputs and outputs through the
  environment, so those reads are also owning-boundary exceptions.
- **Transitional exception.** A call site that has not yet been migrated keeps
  a temporary exception whose reason names the tracked migration issue, and the
  attribute is removed when the call site moves to `EnvContext`.

Keep the attribute on the smallest enclosing item. Do not add a new exception
to silence a warning without either an owning-boundary justification or a
tracked migration.

Tests build their inputs with `EnvContext::for_testing(...)` or
`EnvContext::default().with_env(...)`, then pass the snapshot to the
context-aware entrypoint. Never call `std::env::set_var` in a test: it races
with every other test in the process and leaks state between them. The
dependency-injection patterns are described in
[reliable testing in Rust](reliable-testing-in-rust-via-dependency-injection.md).

Two setup boundaries carry the snapshot explicitly:

- `WasmChannelSetupRequest` supplies the `EnvContext` used for WASM channel
  credential fallback to `setup_wasm_channels_from_context`.
- `OrchestratorSetupContext` supplies the startup snapshot to
  `setup_orchestrator_from_context`.

The `wat` development dependency compiles the minimal WebAssembly component
fixture used by the WASM channel setup tests; it is not part of the runtime
dependency graph.

### Monotonic clock seam for duration measurement

When a component must measure elapsed time (rather than compare against a
wall-clock timestamp), prefer a narrow monotonic seam over `mockable::Clock`.
`mockable::Clock` exposes `SystemTime`, which can move backwards; elapsed
duration measurement requires a source guaranteed to be non-decreasing.

`BuildSoftwareTool` demonstrates the pattern:

```rust
pub trait MonotonicClock: Send + Sync {
    fn now(&self) -> std::time::Instant;
}
```

- **Production:** `StdMonotonicClock` delegates to `Instant::now()`.
- **Tests:** `FixedMonotonicClock::with_elapsed(duration)` seeds two
  pre-computed instants so tests can assert the exact elapsed value rather than
  `> Duration::ZERO`.

Inject the clock via `Arc<dyn MonotonicClock>` and expose a
`#[cfg(test)] pub(crate) fn new_with_clock(...)` constructor following the same
dependency injection conventions as `mockable`-backed abstractions.

Use `mockable::Clock` for wall-clock comparisons (cache expiry, scheduling). Use
`MonotonicClock` when only elapsed duration matters.

## 18. AppBuilder

`AppBuilder` owns the mechanical bootstrap sequence for host startup. It
constructs `AppComponents` in phase order and keeps activation of runtime side
effects separate from construction so tests can avoid background I/O.

### Two-phase bootstrap

`build_components()` separates construction from activation:

```rust
// Production usage (src/startup/phases.rs::phase_build_components):
let (components, side_effects, env_context) = AppBuilder::new_with_context(
    AppBuilderParams { config, flags, toml_path, session, log_broadcaster },
    env_context,
)
.build_components_with_context()
.await?;
side_effects.start();   // activates background tasks after construction

// Test usage (tests/support/test_rig/builder.rs):
let (components, _side_effects) = builder.build_components().await?;
// _side_effects is intentionally discarded — no background I/O during tests
```

The `build_all()` function provides a backward-compatible single-call form; it
invokes `build_components()` and then `side_effects.start()`. The build logic
itself lives in `phase_build_components`; the assembled runtime is consumed
later.

- `init_skills()` runs during `build_components()` construction;
  `RuntimeSideEffects::start()` does not load skills.

### Environment snapshot ownership

Startup owns exactly one environment snapshot. `main()` captures it once with
`capture_config_env_context()` before the Tokio runtime starts, after loading
`.env` files. `phase_pid_and_onboard` then supplies that snapshot to the setup
wizard, which records any credential it collects in its own copy; the phase
returns the wizard's updated snapshot with `.env` merged on top. A key entered
during a `--no-db` first run therefore survives into configuration resolution
even though the secrets store is unavailable.
`phase_load_config_and_tracing_from` loads configuration from the resulting
snapshot rather than rereading process state, and
`phase_onboard_and_load_config` composes the two phases so the binary and its
tests exercise the same hand-off.

Inside that phase, `load_initial_config_from` performs two explicit steps
rather than one call. First, `load_settings_from_context(env)` reads
`settings.json` from `env.axinite_base_dir()` and surfaces an unreadable or
malformed file as `ConfigError`; a missing file yields `Settings::default()`.
Second, `Config::from_context_with_optional_toml(env, &settings, toml_path)`
resolves the configuration from that snapshot, those settings, and the
`--config` path. The path is optional, and `None` still applies the default
`~/.axinite/config.toml` overlay, so omitting `--config` does not drop settings
that exist only there. The reload path applies the same default overlay.

`AppBuilder::new_with_context(params, env_context)` accepts that snapshot and
`build_components_with_context()` returns the updated snapshot alongside the
components and side effects. The returned snapshot is the one propagated to the
orchestrator, gateway, reload manager, and channel setup, so every downstream
consumer resolves environment-backed settings from the same inputs.

`AppBuilder::new(params)` remains for callers that do not already own a
snapshot; it captures the ambient environment once and delegates to
`new_with_context`. `build_components()` is the two-value wrapper over
`build_components_with_context()` for callers that do not need the snapshot
back. Prefer the context-taking forms in new code and in tests.

#### init_skills()

Phase: after tool registry initialization and before extensions. Purpose:
discover local and installed skills, register their tools into the shared
`ToolRegistry`, and expose:

- `SkillRegistry` (`Arc<RwLock<...>>`) for mutation by the agent at
  runtime.
- `SkillCatalog` (`Arc<...>`) for lookups.

Behaviour:

- When `config.skills.enabled = false` it returns `(None, None)`.
- When enabled, it loads skills from `skills.local_dir` and
  `skills.installed_dir` (if present), logs loaded names at debug, and
  registers tool shims into the `ToolRegistry`.

Tests:

- See `src/app.rs` `#[cfg(test)]` for smoke coverage.

#### Skills sub-system internals (`src/skills/`)

The skills sub-system is split into two top-level modules:

| Module                                                | Purpose                                                                                         |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `src/skills/bundle/`                                  | ZIP archive sniffing, path parsing, and passive bundle validation                               |
| `src/skills/file_read.rs` and `src/skills/file_read/` | Runtime `skill_read_file` response types, bundle-relative path policy, and scoped file I/O      |
| `src/skills/install_source.rs`                        | Shared blankness and trimming helpers used by install adapters before they choose a source mode |
| `src/skills/registry/`                                | In-memory registry; discovery, loading, staged install, removal                                 |

#### Shared test assertions

`tests/support/assertions.rs` is the shared assertion module for trace-driven
tests. Prefer these helpers when checking captured responses, tool usage, and
tool result previews instead of open-coding assertion logic in each test file.

Common helpers include:

- `assert_response_contains` and `assert_response_not_contains` for
  case-insensitive response text checks
- `assert_tools_used`, `assert_tools_not_used`, `assert_tool_order`, and
  `assert_max_tool_calls` for tool-call sequencing assertions
- `assert_all_tools_succeeded` and `assert_tool_succeeded` for completed-tool
  status checks
- `assert_tool_result_contains` for case-insensitive preview matching against
  the captured `(tool_name, preview)` results emitted by the test rig
- `verify_expects` for applying `TraceExpects` fixtures to a captured test run

Keep broad behavioural coverage in the E2E trace fixtures, and place focused
helper regression tests in `tests/support_unit_tests/assertions_tests.rs` so
they run once instead of being duplicated across every E2E binary.

#### AppBuilderFlags

`AppBuilderFlags` controls optional construction behaviour:

Table: `AppBuilderFlags` fields and effects.

| Field                  | Type              | Effect                                                                                                                                           |
| ---------------------- | ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `no_db`                | `bool`            | Skip database initialization                                                                                                                     |
| `workspace_import_dir` | `Option<PathBuf>` | Directory to import into the workspace on activation; captured at construction so `RuntimeSideEffects::start()` does not re-read the environment |

## 19. Fast local validation loop

For quick host-side iteration on Linux or WSL with the current branch
assumptions:

```bash
set -o pipefail
/usr/bin/time -f 'ELAPSED %E\nMAXRSS_KB %M' \
  cargo check --no-default-features --features libsql --timings \
  2>&1 | tee /tmp/check-axinite-$(git branch --show-current | tr '/' '-').out
```

The standard fast host-side test path is now:

```bash
set -o pipefail
cargo nextest run --workspace --no-default-features --features libsql \
  2>&1 | tee /tmp/nextest-axinite-$(git branch --show-current | tr '/' '-').out
```

To compare behaviour against the legacy harness, use `make test-cargo` or
`make test-matrix-cargo`.

## 20. Self-repair internals

The agent loop starts the self-repair subsystem in `src/agent/agent_loop.rs` as
two cooperating background tasks:

- `RepairTask` runs the periodic detection-and-repair cycle.
- A notification forwarder receives `RepairNotification` values and converts
  them into `OutgoingResponse::text("Self-Repair: ...")`, runs the normal
  `BeforeOutbound` hook path, and then broadcasts them with the routed channel
  metadata carried on each notification.

The implementation lives in `src/agent/self_repair/` and follows the
[architecture decision record (ADR) 0006](./adrs/adr-0006-dual-trait-pattern-for-dyn-backed-async-interfaces.md)
dual-trait pattern already used elsewhere in the repository:

- `traits.rs` defines the dyn-safe `SelfRepair` boundary plus the native async
  sibling trait `NativeSelfRepair`.
- `default.rs` implements `DefaultSelfRepair`, including threshold-based stuck
  job detection using `ContextManager::find_stuck_contexts()` and
  `JobContext::stuck_since()`.
- `task.rs` owns the periodic repair loop, notification best-effort delivery,
  and cooperative shutdown through a `oneshot` channel.
- `types.rs` holds the shared value types such as `StuckJob`, `BrokenTool`,
  `RepairResult`, and `RepairNotification`.

### DefaultSelfRepair helper methods

The `DefaultSelfRepair` tool-repair flow is split across a small type alias and
six helper methods in `src/agent/self_repair/default.rs` and
`src/agent/self_repair/default_repair_helpers.rs`:

Table: Repair subsystem method summaries — signatures and purposes.

| Method                          | Signature summary                                                                                                                               | Purpose                                                                                                                                                                                                                                                              |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `BuilderAndDb`                  | `type BuilderAndDb<'a> = (&'a Arc<dyn SoftwareBuilder>, &'a Arc<dyn Database>)`                                                                 | Type alias used by `validate_repair_preconditions` to return the configured builder and store without a long tuple type at the call site.                                                                                                                            |
| `validate_repair_preconditions` | `(&self, tool: &BrokenTool) -> Result<BuilderAndDb<'_>, RepairResult>`                                                                          | Checks that a builder and store are configured before repair starts. Missing dependencies are logged and returned as `RepairResult::ManualRequired` so callers can stop before claiming or mutating repair state.                                                    |
| `build_repair_requirement`      | `(tool: &BrokenTool) -> Result<BuildRequirement, RepairError>`                                                                                  | Validates the tool name via `ProjectName::new`, then constructs the `BuildRequirement` carrying the tool name, last error, failure count, WASM tool type, Rust language, and the `http`/`workspace` capability set. Returns `RepairError::Failed` for invalid names. |
| `handle_build_result`           | `(result: BuildResult, tool: &BrokenTool, store: &dyn Database) -> Result<RepairResult, RepairError>`                                           | Inspects the build outcome. On success, it logs, calls `store.mark_tool_repaired`, and returns `RepairResult::Success`; on failure, it logs and returns `RepairResult::Retry` with an attempt-number message.                                                        |
| `attempt_repair_build`          | `(tool: &BrokenTool, store: &dyn Database, builder: &dyn SoftwareBuilder, requirement: &BuildRequirement) -> Result<RepairResult, RepairError>` | Invokes `builder.build(requirement)` and delegates the result to `handle_build_result`. Builder-level errors are caught here and converted into `RepairResult::Retry` with a `"Repair build error: …"` message.                                                      |
| `load_persisted_broken_tool`    | `(store: &dyn Database, tool: &BrokenTool) -> Result<Option<BrokenTool>, RepairError>`                                                          | Reloads the current broken-tool row by name through `store.get_broken_tool_by_name` so repair-attempt limits are enforced against persisted state when available. Database errors are mapped to `RepairError::Failed`.                                               |
| `execute_repair`                | `(&self, tool: &BrokenTool, builder: &dyn SoftwareBuilder, store: &dyn Database) -> Result<RepairResult, RepairError>`                          | Runs the post-claim repair body: enforces `max_repair_attempts`, builds the repair requirement, increments persisted repair attempts, and delegates the build to `attempt_repair_build`.                                                                             |

The production `builder: Option<Arc<dyn SoftwareBuilder>>` field remains
unconditional because `validate_repair_preconditions` reads it. Builder wiring
through `DefaultSelfRepair::with_builder`, the `ToolRegistry`-backed `tools`
state, and the related `extras` helper module are compiled only under
`#[cfg(test)]`. Automatic broken-tool repair is therefore unwired in production
and returns `RepairResult::ManualRequired` when no builder exists. Ordinary
self-repair tests compile this support without a feature gate; the
`self_repair_extras` feature was removed.

Only `validate_repair_preconditions` and `execute_repair` access instance
state. The other helper methods are static associated functions. Their unit
tests live in `src/agent/self_repair/default_tests/`.

### Tool-repair concurrency model

The three private helpers invoked by `repair_broken_tool`
(`build_repair_requirement`, `attempt_repair_build`, `handle_build_result`) are
static associated functions with no shared mutable state. Concurrent calls for
different tools are therefore safe: each call operates on its own `BrokenTool`
and `BuildResult` values.

`repair_broken_tool` claims an in-process repair slot for the same `tool.name`
before calling `store.increment_repair_attempts`. Concurrent calls for the same
tool through the same `DefaultSelfRepair` instance return `RepairResult::Retry`
until the active claim is released, so only the claimed call increments
attempts and may later call `store.mark_tool_repaired`.

The claim is process-local. Distributed callers still need database-level
idempotency or scheduler-level at-most-once repair semantics if multiple
processes can repair the same tool concurrently.

The helper chain holds no locks across `.await` points. If the future is
dropped, the process-local repair claim is released; external mutations that
already completed, such as `store.increment_repair_attempts`, `builder.build`,
or `store.mark_tool_repaired`, are not rolled back.

### Metrics

Self-repair metrics are compiled only when the `metrics` feature is enabled:

```bash
cargo test --features metrics
```

The feature enables the `metrics` crate and emits these measurements from the
tool-repair path:

Table: Self-repair metrics.

| Metric                      | Type      | Labels                                 | Emitted when                                                                                                                             |
| --------------------------- | --------- | -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `axinite.repair.outcome`    | counter   | `result="success"`                     | `handle_build_result` marks a repaired tool successfully                                                                                 |
| `axinite.repair.outcome`    | counter   | `result="retry"`                       | `handle_build_result` receives a failed build result, or `repair_broken_tool` rejects a same-tool repair because a claim is already held |
| `axinite.repair.outcome`    | counter   | `result="manual"`                      | `repair_broken_tool` stops at a precondition path such as missing builder or store                                                       |
| `axinite.repair.error`      | counter   | `category="claim_poisoned"`            | `RepairClaims::claim_tool` cannot lock the process-local claim set because the mutex is poisoned                                         |
| `axinite.repair.error`      | counter   | `category="load_persisted"`            | `repair_broken_tool` cannot reload persisted broken-tool state                                                                           |
| `axinite.repair.error`      | counter   | `category="requirement_build"`         | `execute_repair` cannot build a repair requirement, usually because the tool name is invalid                                             |
| `axinite.repair.error`      | counter   | `category="increment_repair_attempts"` | `execute_repair` cannot persist the repair-attempt increment                                                                             |
| `axinite.repair.error`      | counter   | `category="mark_tool_repaired"`        | `handle_build_result` cannot mark a successfully rebuilt tool as repaired                                                                |
| `axinite.repair.latency_ms` | histogram | none                                   | `repair_broken_tool` has acquired a claim and is about to return                                                                         |

Latency starts immediately after the in-process repair claim is acquired, so
manual precondition exits and duplicate-claim retries do not emit latency.
Export pipeline wiring, such as Prometheus or OpenTelemetry integration, is out
of scope for this feature flag.

#### Reliability metrics

The `metrics` feature also gates the reliability counters for startup
configuration loading, hot reload, secret injection, and WASM channel
credentials. It only enables the emission points: no recorder or exporter is
bundled, so enabling the feature without installing a recorder drops the
counters.

Table: Reliability metrics.

| Metric                             | Type    | Labels                                                                                 |
| ---------------------------------- | ------- | -------------------------------------------------------------------------------------- |
| `axinite.startup.config_load`      | counter | `outcome` = `success` \| `settings_error` \| `config_error`                            |
| `axinite.reload.outcomes`          | counter | `outcome` = `success` \| `http_removed` \| `config_error` \| `listener_error`          |
| `axinite.reload.secret_injection`  | counter | `outcome` = `injected` \| `missing` \| `retained_after_error` \| `error`               |
| `axinite.wasm.channel_credentials` | counter | `outcome` = `injected` \| `partial` \| `missing` \| `list_error` \| `decryption_error` |

All labels are fixed compile-time constants; no paths, identifiers, or secret
values are attached. For `axinite.wasm.channel_credentials`, `partial` means a
channel declared several credentials and only some of them resolved, while
`missing` means none resolved. A diagnostic warning logs the `declared` and
`resolved` counts without secret names or values.

Every outcome is also emitted through `tracing` on channels
`startup.config_load`, `reload.outcome`, `reload.secret_injection`, and
`wasm.channel_credentials`. Success and `injected` outcomes log at `debug`;
every non-success outcome logs at `info`, so a default production build
surfaces failures without the `metrics` feature. Config-load and reload cycles
run inside fieldless spans (`startup.config_load` and `reload.cycle`,
respectively) that carry no sensitive fields.

Tests assert these counters through `src/testing/metrics.rs`, which is compiled
only with the `metrics` feature, so both the test and its assertions are gated
on that feature. `record()` installs an in-process recorder once per process
and returns a `RecordingGuard`. While the guard is alive, counters incremented
on that thread are captured and increments from other threads are ignored,
which isolates a test from unrelated telemetry call sites reached by other
tests in the same process. The guard is exclusive: a second `record()` blocks
until the first guard is dropped, and acquiring a guard clears the captured
counters. `counter(name, outcome)` returns the value recorded since the guard
was acquired, or `0` when the counter was not emitted. The capture is
thread-scoped, so a test that moves the production path onto a multi-thread
runtime must acquire the guard on the thread that performs the work; the
repository's `#[tokio::test]` tests use the current-thread runtime and satisfy
that requirement by default.

### In-process repair claim tracking

`RepairClaims` (in `src/agent/self_repair/repair_claim.rs`) maintains a
`Mutex<HashSet<String>>` of tool names whose repair is currently active within
one `DefaultSelfRepair` instance.

`RepairClaims::claim_tool(tool)` locks the set and:

- Returns `Ok(Some(ToolRepairClaim))` when the tool name is not already
  present, inserting it into the set.
- Returns `Ok(None)` when the tool name is already in the set
  (another repair is in progress for the same tool).
- Returns `Err(RepairError::Failed)` when the mutex is poisoned.

`ToolRepairClaim` is a Resource Acquisition Is Initialization (RAII) guard whose
`Drop` implementation removes the tool name from the set, releasing the claim
for subsequent callers. Claims are process-local; no distributed locking is
performed.

### CapturingStore test infrastructure

`CapturingStore` (in `src/testing/null_db/capturing_store/`) is the primary
test double for `DefaultSelfRepair` integration tests. PR `#168` added the
following members:

Table: CapturingStore self-repair test additions.

| Member                                            | Kind                               | Purpose                                                                                       |
| ------------------------------------------------- | ---------------------------------- | --------------------------------------------------------------------------------------------- |
| `Calls::repaired_tools`                           | `Mutex<Vec<String>>`               | Records each tool name passed to `mark_tool_repaired` in call order                           |
| `Calls::record_repaired_tool`                     | async method                       | Appends a tool name to `repaired_tools`; called by the `NativeToolFailureStore` impl          |
| `CapturingStore::mark_repaired_error`             | `SyncMutex<Option<DatabaseError>>` | Holds an optional one-shot error for the next `mark_tool_repaired` call                       |
| `CapturingStore::failing_mark_tool_repaired_once` | constructor                        | Creates a store that fails the first `mark_tool_repaired` call with the given `DatabaseError` |
| `CapturingStore::take_mark_repaired_error`        | private method                     | Takes and clears the stored error; subsequent calls delegate to `self.inner`                  |

The `NativeToolFailureStore` impl for `CapturingStore` in
`src/testing/null_db/capturing_store/delegation.rs` now handles
`mark_tool_repaired` directly: it records the call, checks for a pending error
via `take_mark_repaired_error()`, and either returns the error or delegates to
`self.inner`.

Unit tests for `handle_build_result` use `failing_mark_tool_repaired_once` to
verify that database errors during repair marking are propagated as
`RepairError::Failed`.

### Self-repair test helper module

`src/agent/self_repair/default_tests/helpers.rs` provides shared constructors
for default self-repair unit tests. Exported items:

Table: Default self-repair shared test helpers.

| Item                                                              | Kind       | Purpose                                                                                                  |
| ----------------------------------------------------------------- | ---------- | -------------------------------------------------------------------------------------------------------- |
| `stub_broken_tool(name, last_error, repair_attempts)`             | function   | Constructs a minimal `BrokenTool` with `failure_count = 3` and `Utc::now()` timestamps                   |
| `stub_build_requirement()`                                        | function   | Returns a `BuildRequirement` for `"test-tool"`, `SoftwareType::WasmTool`, `Language::Rust`               |
| `stub_build_result(is_success, error, iterations, is_registered)` | function   | Returns a `BuildResult` with `build_id = Uuid::nil()` and the given outcome fields                       |
| `StubBuilderOutcome`                                              | enum       | Configures `StubSoftwareBuilder::build` to either return a `BuildResult` or a `ToolError::BuilderFailed` |
| `StubSoftwareBuilder`                                             | struct     | Implements `NativeSoftwareBuilder`; `analyze` and `repair` always error                                  |
| `FailingRepairStore`                                              | type alias | Alias for `CapturingStore` configured to fail `mark_tool_repaired`                                       |
| `failing_repair_store()`                                          | function   | Constructs a `FailingRepairStore` via `CapturingStore::failing_mark_tool_repaired_once`                  |

These helpers are `pub(super)` and available only to the sibling test
submodules declared in `default_tests.rs`.

When modifying this path, keep three invariants in mind:

- `RepairTask` shutdown must remain cooperative, including during active repair
  awaits.
- Repair notifications must remain best-effort so a slow consumer cannot stall
  the repair cycle.
- User-facing behaviour changes in self-repair should update both
  [Jobs and Routines](./jobs-and-routines.md) and the
  [User's Guide](./users-guide.md).

## 21. Database-backed work

For work on the default feature set or PostgreSQL-backed tests, prepare a local
database with `pgvector` enabled:

```bash
createdb axinite
psql axinite -c "CREATE EXTENSION IF NOT EXISTS vector;"
```

Then set the database connection variable:

Variable: `DATABASE_URL` Meaning: PostgreSQL connection URL used by the app.
Default or rule: Required for PostgreSQL-backed work. For local development,
`postgres://localhost/axinite` is a typical example; include the correct user,
password, host, port, and database name when a local setup requires them.

Example:

```bash
export DATABASE_URL=postgres://localhost/axinite
```

Adjust the connection string if the local PostgreSQL instance requires a
different host, user, or password.

### When a skipped Postgres test is legitimate

`try_test_pg_db` in `src/testing/postgres.rs` returns `None` when the database
is unreachable, and the fixtures that call it return early. That is what lets a
developer with no local Postgres run the rest of the suite, and it is the right
default on a checkout.

It is the wrong default on a lane that starts a Postgres service and points the
tests at it. There, a skip reports success for tests that never connected, and
the lane publishes coverage measured without them. A lane says so by exporting
`AXINITE_REQUIRE_POSTGRES`, and the skip stops being available.

| Variable                   | Value                            | Effect                                           |
| -------------------------- | -------------------------------- | ------------------------------------------------ |
| `AXINITE_REQUIRE_POSTGRES` | unset, empty or whitespace       | An unreachable database skips the Postgres tests |
| `AXINITE_REQUIRE_POSTGRES` | any other value, readable or not | An unreachable database fails the run            |

Three things about the shape are deliberate.

**Only one cell of the table changes.** An authentication or configuration
mistake was never skippable: `is_database_unavailable` lists transport and
name-resolution failures only, so a passwordless URL has always failed loudly.
The requirement closes the remaining hole, which is a service that did not
start.

**A value that cannot be read is still a promise.** The requirement is read with
`std::env::var_os`, so a value the platform cannot render as Unicode is
`Required`, not unset. Reading it with `std::env::var(..).ok()` folds that read
failure onto the same `None` as an absent variable, which hands the skip back
to the lane that asked for it to be gone, and says nothing.

**The coverage jobs run the Postgres legs on the embedded cluster and promise
it.** `coverage.yml` starts no database service and exports no database URL: a
named `TEST_DATABASE_URL` would take precedence over the cluster. Every leg of
the `coverage` matrix bears Postgres: its default leg passes
`--features embedded-postgres` and its all-features leg has the feature through
`--all-features`. One unconditional step appends `AXINITE_REQUIRE_POSTGRES` to
`$GITHUB_ENV`, so a leg whose cluster cannot be had fails instead of reporting
coverage for tests that never ran. The libsql-only leg is the `coverage-libsql`
job, the CodeScene publisher: it starts no service, exports neither variable,
compiles without `postgres` and keeps its skip. `test.yml`'s `Run Tests` step
derives the same promise from its leg's flags.

`tests/workflow_contracts/coverage_database_test.py` and
`tests/workflow_contracts/embedded_postgres_legs_test.py` hold the contracts.
They assert that each leg of the `coverage` matrix compiles the `postgres`
feature, resolved against the root manifest's `default` list (in
`_cargo_features.py`), because `postgres` is a default feature and a leg gets
it unless it passes `--no-default-features`; that each of those legs enables
`embedded-postgres`, in `coverage.yml` and in `test.yml`'s `tests` job on every
event; that neither coverage job declares `services` or exports a database URL;
that exactly one unconditional step of `coverage` appends the promise to
`$GITHUB_ENV`; and that `coverage-libsql` exports no promise and compiles
without `postgres`.

The Rust side is tested in three layers, because the first two are each
satisfied by a defect the third catches. `src/testing/postgres/tests.rs` holds
a decision table over `skip_is_allowed` and `PostgresRequirement`, which is
pure and says what each of the four cells means. Above that,
`try_pg_db_at(url, requirement)` is driven against a refused connection on
`127.0.0.1:1`, so the real error classification and the real branch run rather
than a hand-built error. Both of those would still pass if `try_test_pg_db`
handed the decision `Optional` instead of `from_env()`, which is the whole
change, so the third layer asserts the wiring: an `#[ignore]`d test calls
`try_test_pg_db` itself, and five cases run it in a child process with
`AXINITE_REQUIRE_POSTGRES` unset, empty, whitespace, `1` and `false`, reading
the child's exit status as the decision. A child process rather than a
`set_var` because the environment is process-wide and is not a structural
reason to serialize a test binary; the parent also asserts that the child ran a
test at all, since a renamed child would otherwise make every case pass on a
process that ran nothing.

### libSQL test databases

Unit tests that exercise the libSQL backend call `LibSqlBackend::new_memory()`
rather than `new_local()`. `new_memory()` creates a UUID-named file in the OS
temp directory so that multiple connections within a single test share state,
matching production semantics. The shared database handle removes that file and
its `-wal`/`-shm` sidecars automatically when the final clone is dropped, so
tests should not leave artefacts behind on disk.

Do **not** use `new_local()` in unit tests; reserve it for integration tests or
tests that specifically require filesystem-path behaviour.

The libSQL connector uses the narrowly patched `hyper-rustls` crate in
`crates/hyper-rustls/`; the libSQL SDK itself remains the unchanged published
crate. The patched crate is a non-publishable root-workspace member and shares
the root lockfile, so it does not add an audited dependency graph. Run its
loopback contract tests with `make test-libsql-transport`; `make test` includes
that target. Workspace nextest includes its default HTTP/1 TLS tests; the
dedicated target exercises all features, including HTTP/2, once per CI trigger
alongside `make lint-libsql-transport`. See
[`crates/hyper-rustls/UPSTREAM.md`](../crates/hyper-rustls/UPSTREAM.md) for
source provenance and the patch's maintenance boundary.

### LibSqlDatabase shared handles

`LibSqlBackend` owns an `Arc<LibSqlDatabase>` rather than a raw libSQL database
handle. That wrapper exists for two reasons:

- satellite stores such as the secrets and WASM stores can call
  `shared_db()` and open their own per-operation connections without reopening
  a different database
- temp-file-backed test databases created by `new_memory()` keep their
  cleanup metadata on the shared handle, so the `.db`, `-wal`, and `-shm` files
  live until the final shared owner is dropped

If a constructor or store used to accept a backend directly and now accepts
`Arc<LibSqlDatabase>`, that is usually a signal that it should share the same
underlying file while creating its own connections via
`LibSqlDatabase::connect()`.

### Type-change propagation through store constructors

The `Arc<libsql::Database>` → `Arc<LibSqlDatabase>` change propagates to every
store that previously held a raw `Arc<libsql::Database>`. Each affected
constructor now accepts `Arc<LibSqlDatabase>`:

| Store                    | Field                     | Constructor parameter             |
| ------------------------ | ------------------------- | --------------------------------- |
| `LibSqlSecretsStore`     | `db: Arc<LibSqlDatabase>` | `new(db: Arc<LibSqlDatabase>, …)` |
| `LibSqlWasmChannelStore` | `db: Arc<LibSqlDatabase>` | `new(db: Arc<LibSqlDatabase>)`    |
| `LibSqlWasmToolStore`    | `db: Arc<LibSqlDatabase>` | `new(db: Arc<LibSqlDatabase>)`    |

The shared handle is obtained at startup via `LibSqlBackend::shared_db()`,
which now returns `Arc<LibSqlDatabase>` instead of `Arc<libsql::Database>`:

```rust
// Obtaining the shared handle (unchanged call site):
let db: Arc<LibSqlDatabase> = backend.shared_db();

// Constructing a store with the shared handle:
let secrets_store = LibSqlSecretsStore::new(Arc::clone(&db), crypto);
let channel_store = LibSqlWasmChannelStore::new(Arc::clone(&db));
let tool_store    = LibSqlWasmToolStore::new(Arc::clone(&db));
```

The `busy_timeout` PRAGMA that each store previously ran after connecting is
now applied once inside `LibSqlDatabase::connect()`, so it is no longer
necessary — and must not be duplicated — in individual store `connect()`
methods.

## 22. Dispatcher architecture

The dispatcher orchestrates interactive chat turns by preparing an LLM
`ReasoningContext`, running a tool-aware agentic loop, and converting loop
outcomes into channel outputs. It is decomposed into three layers:

- Core (`src/agent/dispatcher/core.rs`): builds `RunLoopCtx`, computes
  iteration thresholds via `compute_loop_thresholds` (yields
  `LoopThresholds { nudge_at, force_text_at, hard_ceiling }`), prepares prompts
  and active skills, and instantiates the delegate.
- Delegate (`src/agent/dispatcher/delegate/*`): per-iteration control
  — prompt refresh; LLM call; three-phase tool pipeline (preflight → execution
  → post-flight); status, auth, and image-sentinel handling.
- Types (`src/agent/dispatcher/types.rs`): pure helpers and simple data
  structures (preview truncation, auth parsing, message compaction, etc.).

Key dispatcher APIs:

- `RunLoopCtx`: per-run container that carries the session handle,
  `thread_id`, and the turn's initial messages.
- `compute_loop_thresholds(max_tool_iterations) -> LoopThresholds`:
  - `nudge_at`: inject a gentle “prefer text” hint before forcing text.
  - `force_text_at`: disable tools and force the LLM to produce text.
  - `hard_ceiling`: safety net that guarantees termination.
- `ChatDelegate` (internal): implements preflight, execution
  (inline/parallel), ordered post-flight folding, status broadcast, and
  auth/image side-effects. Status-send failures are explicitly ignored to keep
  UI updates non-blocking.

### Dispatcher and Thread-Operations Module Structure

PR `#122` decomposed two previously monolithic source files into cohesive
submodule trees. Developers extending or debugging the chat agent should
navigate to the modules described below rather than to the old monolithic
dispatcher and thread-operations files, which have since been split into
focused units.

### Control flow

```mermaid
sequenceDiagram
  participant UI as Channel/UI
  participant Agent
  participant Delegate
  participant LLM
  participant Tools

  UI->>Agent: IncomingMessage
  Agent->>Delegate: Build + thresholds + prompts (RunLoopCtx)
  Delegate->>LLM: respond_with_tools(...)
  alt ToolCalls
    Delegate->>Tools: Preflight (hooks/approval)
    Delegate->>Tools: Execute (inline/parallel)
    Delegate->>Agent: Record + Status + Auth/Image
    Delegate->>LLM: Fold tool_results + retry
  else Text
    Delegate-->>Agent: Response(text)
  end
  Agent-->>UI: Outbound message / NeedApproval
```

### Atomic terminal job persistence

Use `Database::persist_terminal_result_and_status(...)` with
`TerminalJobPersistence` whenever a code path must persist a terminal
`agent_jobs` status and its matching `job_events` row as one unit. This is the
required path for worker completion, failure, and stuck transitions where split
writes could leave the job row and event history out of sync.

Prefer the atomic path instead of separate status and event writes when all of
the following are true:

- the status transition is terminal (`completed`, `failed`, or `stuck`)
- the event payload is the canonical terminal result that history readers and
  SSE consumers expect
- the caller must roll back the terminal transition if either write fails

The contract is:

- the `agent_jobs` update and the `job_events` insert succeed together or are
  both rolled back
- the API returns an error when the job does not exist, the job is not a
  direct agent job, or the backend cannot complete the transaction
- callers remain responsible for restoring any in-memory state if the atomic
  write fails after the local state machine has already advanced

Backend expectations:

- PostgreSQL executes both writes inside one database transaction and rolls
  back both records on any failure
- libSQL follows the same all-or-nothing contract for the writes it owns, but
  callers should still treat transport or replication failures as failed writes
  and retry or roll back their in-memory state accordingly
- `NullDatabase` accepts the call for tests and does not persist anything

Common failure modes include missing jobs, non-direct jobs, constraint
violations, serialization errors, and pool or transport failures. Callers
should surface the error, avoid assuming the terminal state was stored, and
delegate retry or compensation to the workflow that owns the job.

Example:

```rust
store
    .persist_terminal_result_and_status(TerminalJobPersistence {
        job_id,
        status: JobState::Completed,
        failure_reason: None,
        event_type: SandboxEventType::from("result"),
        event_data: &serde_json::json!({
            "status": "completed",
            "success": true,
            "message": "Job completed successfully",
        }),
    })
    .await?;
```

Migration guidance:

- replace paired terminal `update_job_status(...)` and `save_job_event(...)`
  calls with `persist_terminal_result_and_status(...)`
- keep non-terminal progress updates on the older separate APIs
- add rollback regression coverage for both supported backends before
  releasing new terminal transitions

## 23. End-to-end (E2E) prerequisites

For browser-based tests, build the virtualenv outside the worktree because
`make interrogate` scans `tests/`:

```bash
cd tests/e2e
uv venv --python 3.12 /tmp/axinite-e2e-venv
uv pip install --python /tmp/axinite-e2e-venv/bin/python -e .
/tmp/axinite-e2e-venv/bin/playwright install --with-deps chromium
/tmp/axinite-e2e-venv/bin/python -m pytest scenarios/
```

The CI E2E workflow currently builds the binary once, uploads it, and fans test
slices out from that artefact. That is the closest existing example of the
faster compile-once, fan-out pattern the compile-time reduction effort should
reuse elsewhere.

The browser suite's `axinite_server` fixture writes the server's combined
stdout and stderr to `axinite-server.log` in the run's temporary directory, not
to a pipe, because nothing reads a pipe after start-up and a full one would
block the server's logging. `conftest.py` keeps the last 16 KiB of it, with the
test auth token redacted, for two uses: the start-up failure message and an
"axinite server log (tail)" section on the report of any failed test phase,
setup included. A log that cannot be read is reported as unavailable rather
than as empty. `tests/e2e/test_server_log.py` covers that behaviour, and
`tests/e2e/test_page_fixture.py` covers the fixture's ordering and cleanup,
both without a server or browser; the `core` group in `e2e.yml` runs them. The
`page` fixture also waits for the page's `EventSource` to be open before
yielding, because the connection label reads "Connected" in the static HTML
before the stream opens, and it closes its browser context even when that wait
times out.

## 24. Trace and channel test helpers

Three test-support helpers were added in PR `#161` to make replay-based and
worker-coverage tests more reliable.

### `load_trace_with_mutation`

Declared in `tests/support/trace_types.rs`, re-exported from
`tests/support/trace_llm.rs`.

Signature:

```rust
pub async fn load_trace_with_mutation<F>(
    path: impl AsRef<Path>,
    mutate: F,
) -> anyhow::Result<LlmTrace>
where
    F: FnOnce(&mut serde_json::Value),
```

Reads a JSON trace fixture, deserializes it into a `serde_json::Value`, applies
the caller-supplied `mutate` closure, then re-deserializes the result into
`LlmTrace`. Use this instead of `LlmTrace::from_file_async` whenever a fixture
field must be patched at test time, for example, rewriting a hard-coded temp
path to the actual test directory:

```rust
let trace = load_trace_with_mutation("fixtures/trace.json", |v| {
    v["steps"][0]["response"]["tool_calls"][0]["arguments"]["path"] =
        serde_json::json!(test_dir.path().to_str().unwrap());
})
.await?;
```

### `tool_calls_completed_async`

Declared on `TestChannel` and forwarded by `TestRig`
(`tests/support/test_rig/rig.rs`).

Signature:

```rust
pub async fn tool_calls_completed_async(&self) -> Vec<(String, bool)>
```

Returns the same data as the synchronous `tool_calls_completed` but acquires
the status-event mutex with `.await` instead of `try_lock`. Use the async
variant inside polling loops where status events may still be arriving when the
assertion runs:

```rust
let completed = tokio::time::timeout(Duration::from_secs(5), async {
    loop {
        let c = rig.tool_calls_completed_async().await;
        if c.iter().any(|(n, ok)| n == "write_file" && *ok) {
            break c;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
})
.await
.expect("timed out waiting for write_file completion");
```

### `captured_status_events_async`

Declared on `TestChannel` and forwarded by `TestRig`.

Signature:

```rust
pub async fn captured_status_events_async(&self) -> Vec<StatusUpdate>
```

Returns a snapshot of all captured `StatusUpdate` values using an awaited mutex
lock. Use this when contention on the status-event lock would cause
`captured_status_events` to panic.

## 25. WASM-specific notes

The repository contains standalone WASM tool and channel crates. Normal host
commands such as `cargo check`, `make typecheck`, and `make test` no longer
auto-build Telegram or other channels from `build.rs`.

The WASM toolchain is still required when intentionally building extensions
because:

- the GitHub WASM tool is built explicitly by `make build-github-tool-wasm`,
- channel build scripts rely on `cargo-component` and `wasm-tools`,
- some CI and release paths rebuild channels or tools as part of
  validation.

When WIT files, standalone extension crates, or channel code change, expect the
WASM toolchain requirements to apply even if the main focus is the Rust host
crate. Common explicit commands are:

- `./scripts/build-wasm-extensions.sh --channels` for all registered
  channels; by default it reuses the shared `target/wasm-extensions/` target
  dir,
- `./channels-src/telegram/build.sh` for a deployable Telegram channel
  artefact with `telegram.wasm`.

For host-side tests that need a real GitHub WASM component instead of a
hand-built fixture, use the shared helper in `src/testing/mod.rs`:
`github_wasm_wrapper() -> anyhow::Result<WasmToolWrapper>`.

This helper:

- builds a `WasmToolWrapper` around the shared GitHub test artefact,
- recovers the exported description and schema before returning, so the
  wrapper exposes the same advertised contract used by runtime
  fallback-guidance tests,
- avoids duplicating WASM runtime preparation in each test module.

Typical usage from an async test or `rstest` fixture is:

```rust
use axinite::testing::github_wasm_wrapper;

#[tokio::test]
async fn github_wasm_fixture_executes() -> anyhow::Result<()> {
    let wrapper = github_wasm_wrapper().await?;
    let definition = wrapper.definition();

    assert_eq!(definition.name, "github");
    Ok(())
}
```

### Internal execution helpers

`WasmToolWrapper::configure_store` lives in `src/tools/wasm/wrapper.rs` as a
private method on `WasmToolWrapper`.

It encapsulates the Wasmtime `Store<StoreData>` lifecycle setup for a single
tool call: store construction, fuel injection when fuel is enabled,
epoch-deadline configuration, and resource-limiter wiring. The method accepts
`host_credentials: Vec<ResolvedHostCredential>` and returns
`Result<Store<StoreData>, WasmError>`, so `execute_sync` does not need to
manage store setup details directly.

When adding new store-level configuration, extend `configure_store` rather than
`execute_sync`. That includes new Wasmtime resource limits, deadline handling,
or per-call credential state that must be present in the `StoreData` before
component instantiation.

`build_fallback_guidance` lives in `src/tools/wasm/wrapper/metadata.rs` and
replaces the former `build_tool_hint`.

It constructs the fallback-guidance string attached to
`WasmError::ToolReturnedError` after a tool call fails. The guidance always
starts with `Retry using the advertised tool schema for {tool_name}.` and uses
the advertised `ToolDefinition.parameters` schema as the canonical language
model (LLM)-facing contract. If available, it also appends the guest's exported
description and a compact advertised-schema excerpt so the retry path stays
aligned with the already-advertised schema instead of relying on a separately
transported one.

In signature terms, it takes the tool name, the advertised schema value, the
guest tool interface, and the mutable store, then returns the rendered
`String`. Long schema excerpts are truncated to the configured maximum line
length and end with `…`.

Modify `build_fallback_guidance` when the fallback-guidance format, labels,
truncation rules, or input set needs to change. Do not use it as a primary
schema-transport mechanism: the canonical schema remains the advertised
`ToolDefinition.parameters` value.

## 26. When to use cargo test versus cargo-nextest

Today:

- repository defaults such as `make test` and `make test-matrix` use
  `cargo-nextest` for the root crate,
- focused standalone WASM crate checks still use `cargo test`,
- the GitHub WASM tool crate still uses `cargo test` from the standard
  repository targets.

For the compile-time reduction effort:

- treat `cargo-nextest` as the normal host-side runner for the root
  crate,
- use `make test-cargo` or `make test-matrix-cargo` when comparison
  against the old harness is needed,
- do not assume standalone WASM crates or every focused test path has
  migrated away from `cargo test`.

## 27. Troubleshooting

- If `cargo` says the pinned toolchain or `wasm32-wasip2` is missing, run
  `make install-build-tools`; `make check-build-tools` says which part is
  absent.
- If builds fail because `wasm-tools` or `cargo-component` is missing,
  reinstall them with `cargo install ... --locked`.
- If local Linux or WSL timings look much slower than CI, verify that
  `clang` and `mold` are installed and that `.cargo/config.toml` is present
  before drawing conclusions.
- If PostgreSQL-backed tests fail on connection, rerun them with
  `--no-default-features --features libsql` until the local database is ready.
- If Playwright is missing browsers, rerun
  `playwright install --with-deps chromium`.

## 28. Hot-reload architecture

The `src/reload/` module provides hot reload for the HTTP webhook settings: it
restarts or stops the listener when the bind address or `channels.http`
presence changes, and pushes a rotated `HTTP_WEBHOOK_SECRET` to live channels.
Other resolved fields, including database-backed settings, are discarded until
the process restarts. This is triggered by the Unix hangup signal (SIGHUP) in
production environments.

### Core traits

Four trait boundaries separate reload policy from I/O:

- `ConfigLoader` — Loads configuration from database (`DbConfigLoader`) or
  the supplied environment snapshot (`EnvConfigLoader`), with the signature
  `load(&self, ctx: EnvContext) -> Result<Config, ConfigError>`.
- `ListenerController` — Controls HTTP listener restarts, implemented by
  `WebhookListenerController` for the webhook server.
- `SecretInjector` — Injects secrets into the `EnvContext` snapshot,
  implemented by `DbSecretInjector` for database-backed secrets. Its signature
  is `inject(&self, ctx: &mut EnvContext)`; the mutable reference is the
  per-cycle snapshot that each reload starts from.
- `ChannelSecretUpdater` — Propagates rotated or cleared channel secrets
  without restarting the channel. `HotReloadManager` uses this boundary in step
  4 of the reload flow to fan out webhook-secret changes to live channels.

Each trait has a native async sibling (`NativeConfigLoader`,
`NativeListenerController`, `NativeSecretInjector`,
`NativeChannelSecretUpdater`) that returns `impl Future` rather than boxed
futures. A blanket implementation converts the native traits to the
dyn-compatible boxed-future form.

### HotReloadManager orchestrator

`HotReloadManager` composes the four boundaries and coordinates the reload
sequence:

1. Inject secrets into the `EnvContext` snapshot
2. Load new configuration
3. Restart the HTTP listener if the bind address changed, restart a
   stopped listener when `channels.http` is present, or call `shutdown()` when
   `channels.http` is removed, so the live listener is torn down cleanly
4. Update channel secrets

The manager is created via `create_hot_reload_manager()` which wires together
the default implementations based on available stores. Prefer
`create_hot_reload_manager_from_context()` when the caller already holds the
startup snapshot; the plain factory captures the ambient environment itself.

The manager starts each reload from the `EnvContext` captured during startup,
then applies secrets supplied by its injector. It does not reread process
variables or `.env` files. Restart the process to apply changes to
environment-backed settings such as `HTTP_HOST` and `HTTP_PORT`. Reload applies
only the HTTP webhook settings: it restarts or stops the listener when the bind
address or `channels.http` presence changes, and pushes a rotated
`HTTP_WEBHOOK_SECRET` to live channels. Other resolved fields, including
database-backed settings, are discarded until the process restarts.

Two wiring rules follow from that boundary:

- **Environment values outrank injected secrets.** The injector writes into the
  snapshot's secret overlay, and `EnvContext::get` prefers environment values
  over that overlay. A non-empty `HTTP_WEBHOOK_SECRET` captured at startup
  therefore keeps winning over a rotated value from the secrets store; the
  rotated value takes effect only when the environment does not set the
  variable or sets it to an empty value, because `EnvContext::get` treats an
  empty string as unset.
- **The listener controller must exist at startup.** The factory wraps the
  `WebhookServer` handle created during startup in a
  `WebhookListenerController` and passes it to the manager. A manager built
  without that handle has no controller, so a reload can neither restart nor
  stop the listener. Create the webhook server during startup and hand it to
  the factory rather than constructing one later.

### Webhook server lifecycle / listener-based API

`WebhookServer::start_with_listener()` and
`WebhookServer::restart_with_listener()` are the listener-oriented variants of
the older bind-by-address lifecycle. They accept a pre-bound
`tokio::net::TcpListener`, which means the caller owns listener acquisition and
bind failure timing before handing the socket to the webhook server.

The contract differs from `start()` and `restart_with_addr()` in three
important ways:

- the caller passes an already-bound listener instead of asking
  `WebhookServer` to bind one internally;
- `config.addr` is updated from `listener.local_addr()` so the stored runtime
  address reflects the real bound socket; and
- the server still merges any queued route fragments into one router on first
  start and saves that router in `merged_router` for later listener restarts.

Use the listener-based API for hot-reload and integration-test flows that need
OS-selected ports, externally managed socket setup, or socket handoff between
components. In both methods, route ownership remains with the server once the
listener has been accepted; callers should finish route registration before the
first start, just as they would with `start()`.

Migration notes for maintainers:

- pre-bind the listener and pass ownership into the method;
- expect the methods to remain async because the serving task is still spawned,
  and graceful shutdown wiring still happens inside `WebhookServer`;
- handle bind and startup failures through `ChannelError::StartupFailed`, which
  now covers listener-derived startup errors as well as internal bind errors;
- prefer `restart_with_listener()` in reload paths when the caller needs to
  validate a replacement listener before the old one is torn down.

### Extension guidance

Adding a new config source:

1. Implement `NativeConfigLoader` for the type.
2. The blanket impl automatically provides `ConfigLoader`.
3. Pass the loader to `HotReloadManager::new_with_context(..)` taking a
   `HotReloadManagerDependencies { .. }` when the caller owns an explicit
   startup snapshot. Use `HotReloadManager::new()` only for early-startup paths
   that genuinely capture the ambient environment; `new()` captures that
   environment itself.

Adding a new listener controller:

1. Implement `NativeListenerController` for the server wrapper.
2. Implement `current_addr()`, `is_running()`, `restart_with_addr()`, and
   `shutdown()`.
3. Expect `shutdown()` to be called when hot reload removes the HTTP
   channel configuration, even if the listener address itself did not change
   beforehand.

### Test stubs

The `src/reload/test_stubs.rs` module provides hand-rolled stubs for testing:

- `StubConfigLoader` — Returns a pre-configured config or error and retains
  the most recent `EnvContext` snapshot supplied to `load()`.
- `StubListenerController` — Records restart calls, can simulate failures.
- `StubSecretInjector` — Records whether `inject()` was called and can add a
  configured key/value to the snapshot.
- `SpySecretUpdater` — Records all secret update calls.

Use these in unit tests to verify manager behaviour without real I/O. Example
usage is in `src/reload/manager/tests.rs`.

## 29. WASM tool schema normalization

WASM tools carry a parameter schema that describes their inputs to the language
model (LLM). The canonical normalization logic lives in
`src/tools/registry/schema.rs`.

### When `normalized_schema` returns `None`

[`schema::normalized_schema`] converts a raw `serde_json::Value` into
`Option<Value>`, returning `None` when the stored schema is effectively missing:

- JSON `Null`.
- Empty or whitespace-only strings.
- Case-insensitive `"null"` strings.
- Placeholder schemas produced by the guest at initial registration
  (matched by `is_placeholder_schema`).

When normalization yields `None`, the registration path falls through to
guest-export recovery — the host asks the compiled WASM component for its own
exported metadata.

### Two-phase registration flow

WASM tool registration is split between preparation and registry insertion. The
preparation helpers live in `src/tools/registry/wasm_preparation.rs`, and the
public registration entry points live in `src/tools/registry/loader.rs`.

#### Preparation pipeline

`prepare_wasm_tool` is the preparation entry point. It accepts a
`WasmToolRegistration` from the loader, compiles `wasm_bytes` through the
runtime, gathers credential mappings from the supplied `Capabilities`, builds
metadata and runtime configuration values, recovers guest metadata when needed,
applies overrides, and returns a `PreparedWasmTool`. It can return `WasmError`
from runtime preparation or component validation failures.

- `PreparedWasmTool` is the hand-off object from preparation to registry
  insertion. It contains the runtime-ready `WasmToolWrapper` plus the
  `CredentialMapping` values that must be persisted only after insertion
  succeeds.
- `WasmMetadataHints` carries the tool name and optional caller-supplied
  description and schema overrides. These hints preserve override precedence:
  explicit registration metadata wins over guest-exported metadata.
- `WasmRuntimeConfig` carries optional execution-time configuration: a
  `SecretsStore` handle and an optional `OAuthRefreshConfig`. Preparation
  attaches the store handle to the wrapper, but it does not read secret
  material.
- `credential_mappings_from_capabilities` extracts HTTP credential mappings
  from `Capabilities` and returns them separately from the wrapper. This keeps
  credential persistence out of the preparation step.
- `recover_guest_metadata` asks the compiled wrapper for exported metadata when
  either description or schema is missing. It returns the original wrapper
  unchanged when both overrides are present, applies guest values only for
  missing fields, and logs a warning or debug event if export fails.
- `apply_wasm_overrides` applies explicit description and schema overrides,
  then attaches runtime-scoped secrets and OAuth configuration. `None` values
  leave the wrapper state unchanged.

See [ADR 0011](adrs/adr-0011-extract-register-wasm-helpers.md) for the
refactoring rationale and the maintenance rule behind this helper split.

#### Registration flow

1. **`register_wasm`** — the lower-level entry point. Accepts raw WASM
   bytes, a pre-compiled runtime, and optional description/schema overrides. It
   calls `prepare_wasm_tool`, registers the prepared wrapper, and persists
   credential mappings only after successful registration. Behaviour is
   unchanged from the monolithic path, except that preparation now returns
   credential mappings separately.

2. **`register_wasm_from_storage`** — the database-driven entry point.
   Loads the stored tool record and binary with integrity verification,
   normalizes description and schema via `normalized_schema` and
   `normalized_description`, then delegates to `register_wasm`.

`persist_credential_mappings` belongs to this registration phase, not the
preparation phase. `register_wasm()` invokes it only after the registry accepts
the prepared wrapper, and `register_wasm_from_storage()` reaches it by
delegating through the same lower-level flow.

#### `SharedCredentialRegistry`

`SharedCredentialRegistry` in `src/tools/wasm/credential_registry.rs` is the
thread-safe store that aggregates credential mappings from all installed WASM
tools. The built-in HTTP tool queries it to resolve credentials for outgoing
requests.

Key public methods:

- `add_mappings(&self, mappings)` — adds ownerless mappings (no tool
  owner assigned; used by callers without a specific tool identity).
- `add_mappings_for_tool(&self, tool_name, mappings)` — replaces the
  named tool's prior mappings with the new set, without touching mappings owned
  by other tools.
- `remove_mappings_for_secrets(&self, owner_id, secret_names)` —
  removes mappings owned by `owner_id` whose `secret_name` matches any of the
  given names. When `secret_names` is empty all mappings owned by `owner_id`
  are removed.
- `remove_mappings_for_tool_secrets(&self, tool_name, secret_names)` —
  thin alias for `remove_mappings_for_secrets` with explicit owner-scoped
  semantics.
- `has_credentials_for_host(&self, host)` — returns `true` if any
  mapping covers the given host, using the `host_matches_pattern` predicate from
  `credential_injector`.
- `find_for_host(&self, host)` — returns all `CredentialMapping` values
  whose host patterns match the given host.

All write operations recover from a poisoned `RwLock` by logging a
`tracing::warn!` event and calling `into_inner()`.

Figure 1. WASM registration sequence showing how `ToolRegistry` delegates to
the preparation pipeline, receives a prepared wrapper plus credential mappings,
registers the wrapper, and persists credential mappings only after successful
registry insertion.

```mermaid
sequenceDiagram
    participant ToolRegistry
    participant WasmToolRegistration as WasmToolRegistration
    participant Runtime
    participant WasmToolPreparation as WasmToolPreparation
    participant CredentialRegistry

    ToolRegistry->>ToolRegistry: register_wasm(reg)
    activate ToolRegistry

    ToolRegistry->>WasmToolPreparation: prepare_wasm_tool(reg)
    activate WasmToolPreparation

    WasmToolPreparation->>Runtime: prepare(reg.name, reg.wasm_bytes, reg.limits)
    activate Runtime
    Runtime-->>WasmToolPreparation: prepared_instance
    deactivate Runtime

    WasmToolPreparation->>WasmToolPreparation: credential_mappings_from_capabilities(&reg.capabilities)
    WasmToolPreparation->>WasmToolPreparation: build WasmMetadataHints
    WasmToolPreparation->>WasmToolPreparation: build WasmRuntimeConfig
    WasmToolPreparation->>WasmToolPreparation: WasmToolWrapper::new(reg.runtime, prepared_instance, reg.capabilities)
    WasmToolPreparation->>WasmToolPreparation: recover_guest_metadata(wrapper, &hints)
    WasmToolPreparation->>WasmToolPreparation: apply_wasm_overrides(wrapper, hints, runtime_config)

    WasmToolPreparation-->>ToolRegistry: PreparedWasmTool { wrapper, credential_mappings }
    deactivate WasmToolPreparation

    ToolRegistry->>ToolRegistry: register(Arc::new(prepared.wrapper))
    alt registration_rejected
        ToolRegistry-->>ToolRegistry: Err(WasmError::ConfigError)
    else registration_accepted
        ToolRegistry->>CredentialRegistry: persist_credential_mappings(name, prepared.credential_mappings)
        ToolRegistry->>ToolRegistry: tracing::debug!("Registered WASM tool")
        ToolRegistry-->>ToolRegistry: Ok(())
    end
    deactivate ToolRegistry
```

The storage path is the one that exercises schema normalization, because
backends may persist placeholder or null schemas that must be stripped before
the guest-export recovery logic can run.

## 30. End-to-end WASM schema regression tests

The `e2e_traces` integration test target includes first-call WASM schema
regression tests introduced in roadmap item `1.2.4`. These tests live in
`tests/e2e_traces/wasm_schema_exposure.rs` and require the `test-helpers`
feature because they import the GitHub test helper
`axinite::testing::github_wasm_wrapper`.

`Cargo.toml` declares `required-features = ["test-helpers"]` for the
`e2e_traces` target, so Cargo skips it gracefully when the feature is absent
rather than emitting a compile error.

### Running the tests

```bash
# Compile and run the full e2e_traces suite:
cargo nextest run --test e2e_traces --features test-helpers

# Run only the WASM schema exposure tests:
cargo nextest run --test e2e_traces --features test-helpers \
  -E 'test(wasm_schema)'

# Verify the target is skipped cleanly without the feature:
cargo check --all --benches --tests --examples
```

### CapturingToolLlm — non-hosted schema verification

For in-process (non-hosted) schema assertions, implement
`axinite::llm::NativeLlmProvider` as a capturing stub that records every
`ToolCompletionRequest` before returning a deterministic response:

```rust
#[derive(Default)]
struct CapturingToolLlm {
    requests: tokio::sync::Mutex<Vec<ToolCompletionRequest>>,
}

impl NativeLlmProvider for CapturingToolLlm {
    async fn complete_with_tools(
        &self,
        request: ToolCompletionRequest,
    ) -> Result<ToolCompletionResponse, LlmError> {
        self.requests.lock().await.push(request);
        Ok(ToolCompletionResponse { /* deterministic stub */ })
    }
    // … remaining required methods …
}
```

Pass the capturing LLM into `TestRigBuilder::with_llm(…)` and inspect
`requests` after the first response to assert schema fidelity before any tool
execution occurs.

### HostedCatalogueHarness — hosted schema verification

For the hosted (worker-proxied) path, `HostedCatalogHarness` in
`src/worker/container/tests/hosted_fidelity.rs` spins up a real Axum server
that:

- serves a controlled `RemoteToolCatalogResponse` at the catalogue route,
- captures every `ProxyToolCompletionRequest` posted to
  `LLM_COMPLETE_WITH_TOOLS_ROUTE`.

Obtain it via the `hosted_catalog_harness` rstest fixture:

```rust
#[rstest]
#[tokio::test]
async fn my_schema_test(
    #[future] hosted_catalog_harness: Result<HostedCatalogHarness, Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let harness = hosted_catalog_harness.await?;

    harness.runtime.register_remote_tools().await?;
    // … drive the worker …

    let requests = harness.captured_requests.lock().await;
    let first = requests.first().expect("expected a proxied request");
    // Assert schema fidelity on first.tools …

    harness.server.abort();
    let _ = harness.server.await;
    Ok(())
}
```

Always abort and await the server join handle at the end of the test to avoid
port leaks between test runs.

### Schema verification pattern

Both harnesses use the same assertion idiom:

```rust
assert_ne!(
    tool.parameters,
    serde_json::json!({
        "type": "object",
        "properties": {},
        "additionalProperties": true
    }),
    "first request must not fall back to the placeholder WASM schema"
);
assert_eq!(
    tool, &expected_definition,
    "the first LLM request must carry the schema advertised at registration time"
);
```

## 31. Bootstrap migration module

`src/bootstrap/migration.rs` provides all helpers for the one-time migrations
that move legacy on-disk configuration into the database and the environment
file.

### Rename-to-.migrated helper

A single `pub(super)` function handles all "mark as processed" renames:

```rust,no_run
pub(super) fn rename_to_migrated(path: &Path) -> io::Result<()>
```

The function appends `.migrated` to the path, logs rename failures at `WARN`
level, and propagates the `io::Error` to the caller. Call sites that treat the
rename as non-fatal discard the result explicitly:

```rust,no_run
let _ = rename_to_migrated(&path);
```

`rename_legacy_bootstrap` is the only call site that additionally emits an
`INFO` log on success; it does so conditionally:

```rust,no_run
if rename_to_migrated(&old_bootstrap).is_ok() {
    tracing::info!("Renamed old bootstrap.json to .migrated");
}
```

This design keeps non-fatal intent visible at every call site rather than
silently swallowing errors inside the helper.

### Migration entry points

| Function                        | Visibility         | Purpose                                                                                                                                                                    |
| ------------------------------- | ------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `migrate_bootstrap_json_to_env` | `pub(crate)`       | Reads `bootstrap.json`, writes `DATABASE_URL` to `.env`, then renames the source file.                                                                                     |
| `migrate_disk_to_db`            | `pub async`        | One-time migration of `settings.json` and sidecar JSON files into the database.                                                                                            |
| `migrate_disk_to_db_from_dir`   | `pub(super) async` | Path-injected helper that migrates legacy disk settings from a supplied Axinite base directory into the database, then best-effort renames the source file to `.migrated`. |
| `rename_legacy_bootstrap`       | `pub(super)`       | Renames `bootstrap.json` to `.migrated`; logs success at `INFO`.                                                                                                           |
| `rename_to_migrated`            | `pub(super)`       | Low-level rename helper used by all migration paths.                                                                                                                       |

For the rationale behind consolidating the rename helpers, see
[ADR-0010](adrs/adr-0010-consolidate-bootstrap-rename-helpers.md).

## 32. Expected follow-up changes

This guide documents the environment as of the current branch. The compile-time
reduction plan is still expected to change some of the standard commands
further, especially around shared extension build artefacts and CI duplication.

When those changes land, this guide must be updated in the same branch so local
setup instructions stay truthful.

- Issue `#35` (PR `#168`): `DefaultSelfRepair::repair_broken_tool` was
  refactored to ≤ 35 lines by extracting `build_repair_requirement`,
  `handle_build_result`, and `attempt_repair_build` as private static helpers.
  No functional changes were made. See `src/agent/self_repair/default.rs` and
  `src/agent/self_repair/default_tests/`.
- Self-repair still has architecture follow-up work: in-process repair
  claim tracking lives in `src/agent/self_repair/repair_claim.rs`, the helper
  path still calls database operations directly, and several repair errors use
  `Uuid::nil()` as a placeholder target id. A future design pass should move
  process-local claim tracking behind an adapter boundary, hide persistence
  operations behind a repository-style interface, and replace placeholder ids
  with domain-shaped repair error data. Kani verification of the claim
  lifecycle remains optional follow-up beyond the current property tests.

## 33. Phased startup pipeline

### WebhookServer test helpers

`WebhookServer` exposes two `#[cfg(test)]`-only methods to eliminate
port-allocation races:

- `start_with_listener(listener: TcpListener)` — accepts a pre-bound
  listener, merges queued route fragments, resolves the live listener address,
  and spawns the server.
- `restart_with_listener(listener: TcpListener)` — shuts the current server
  down, resolves the new listener's address, and spawns a fresh server.

Tests should pre-bind via `TcpListener::bind("127.0.0.1:0")` and pass the
result to these helpers instead of relying on `start()` / `restart_with_addr()`
to pick a free port.

### Workspace store module structure

The libSQL workspace store is split by concern under `src/db/libsql/workspace/`:

- `mod.rs` owns the `NativeWorkspaceStore` implementation and hybrid-search
  orchestration
- `document_ops.rs` owns document CRUD and directory-style listing helpers
- `chunk_ops.rs` owns chunk insertion, embedding updates, and chunk polling
- `fts.rs` owns FTS-only ranking queries
- `vector_search.rs` owns vector-index and brute-force similarity helpers
- `tests.rs` keeps cross-module integration coverage for the hybrid pipeline

Prefer adding logic beside the feature it serves rather than growing `mod.rs`.
Module-local tests should live with the module they exercise, while pipeline
tests belong in `workspace/tests.rs`.

### AppBuilder integration

`phase_build_components` takes the `LoadedConfigContext` from configuration
loading, feeds `AppBuilderFlags` derived from `&Cli` plus the context's
`config`, `toml_path`, and `session` to `AppBuilder`, and returns a
`BuiltComponentsContext` containing the completed `AppComponents`, the deferred
`RuntimeSideEffects`, and the `env_context` returned by
`AppBuilder::build_components_with_context()`. Downstream startup phases pass
that context forward intact: they consume `AppComponents` while assembling the
long-running runtime, and the default run path crosses the
`side_effects.start()` boundary only immediately before the agent loop begins.
Extend `AppBuilderFlags` (in the `axinite` library crate) when a new component
must be conditionally included at startup, then thread the resulting
`AppComponents`, `RuntimeSideEffects`, and `EnvContext` through the appropriate
startup context. A phase must not recapture the environment; forward the
snapshot it receives.

### Parameter-object structs in store helpers

The workspace helpers use small parameter structs such as `AgentScope`,
`FtsSearchParams`, `VectorSearchQuery`, and `VectorIndexQuery` to keep helper
arity below the repository limit and to make call sites describe intent.

Use this pattern when a helper repeatedly threads the same related values
through several internal calls. Keep these structs private or `pub(super)`
unless a wider API boundary genuinely needs them, and prefer names that
describe the query or scope they model instead of generic `Options` suffixes.

### Overview

`src/main.rs` is a thin coordinator. All startup work is delegated to
`src/startup/` submodules and to the binary-only CLI-dispatch helper
`src/main_cli.rs`.

Ownership boundary:

- `src/main_cli.rs` owns standalone subcommand routing for one-shot CLI
  flows such as `axinite tool`, `axinite mcp`, `axinite config`,
  `axinite memory`, and the hidden worker-oriented commands.
- `src/startup/` owns the default `run` path. Its phase modules build
  the shared runtime, start optional services, wire channels, and then enter
  the long-running agent loop.

#### Parameter objects

The following structs were introduced to keep function arity within the
project's four-argument limit:

| Struct                   | Fields                                | Used by                  |
| ------------------------ | ------------------------------------- | ------------------------ |
| `UserTurnRequest`        | `session`, `thread_id`, `content`     | `process_user_input`     |
| `TurnPersistContext<'a>` | `thread_id`, `user_id`, `turn_number` | `persist_tool_calls`     |
| `ApprovalCandidate`      | `idx`, `tool_call`, `tool`            | `build_pending_approval` |

#### Dispatcher delegate (`src/agent/dispatcher/delegate/`)

| File                              | Responsibility                                                                                                                               |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`                          | `ChatDelegate<'a>` struct plus thin `NativeLoopDelegate` wiring for the stage helpers                                                        |
| `loops.rs`                        | Signal checking, pre-LLM preparation, LLM invocation with context-length retry, text-response sanitization, and per-iteration tool refreshes |
| `preflight.rs`                    | Legacy approval helper retained for the dispatcher approval tests                                                                            |
| `tool_exec/mod.rs`                | Tool preflight classification, batch execution, approval detection, and auth handling                                                        |
| `tool_exec/preflight.rs`          | Hook dispatch, approval gating, and runnable-batch construction                                                                              |
| `tool_exec/execution.rs`          | Batch dispatch, inline execution, and the shared resolved-tool pipeline                                                                      |
| `tool_exec/execution/parallel.rs` | Sensitive-parameter capture for spawned parallel tasks                                                                                       |
| `tool_exec/execution/status.rs`   | Tool-start and tool-completion status sinks                                                                                                  |
| `tool_exec/postflight.rs`         | Result folding, auth-barrier handling, preview generation, and image-sentinel emission                                                       |
| `tool_exec/recording.rs`          | Redacted tool-call recording and indexed thread-history updates                                                                              |

#### Advertised-tool snapshot and authority

The dispatcher and the approval continuation must run the implementations the
model was actually offered, not whatever the registry holds later.

- `ChatDelegate` snapshots the tools for the turn in `advertised_tools`. The
  snapshot is built from one `tool_definitions_with_impls` read, so each name
  is paired with the `Arc` that produced it.
- Preflight rejects a tool call whose name is outside that snapshot, and
  `exec_code` refuses a requested name the snapshot does not contain.
- An approval pause is serializable, so it carries names, not objects. The
  agent-owned `AdvertisedStore` keeps the implementation snapshot for each
  pending request; `approved_broker` rebuilds the authority from that snapshot
  and refuses a request whose snapshot is missing, which is the
  resume-after-restart case.
- `JobContext` carries the resulting capability as an opaque `ToolAuthority`.
  The core model stays free of the Monty domain, and `exec_code` narrows the
  capability with `monty_broker()`, failing closed on an absent or foreign
  authority.
- `execute_resolved_tool_with_safety` runs an already-resolved implementation
  through the shared validate, timeout, execute and serialize pipeline.
  `sanitized_status_result` sanitizes an error result for a status sink;
  successful output is left unchanged there because the postflight result fold
  sanitizes it before it reaches the model.

#### Thread operations (`src/agent/thread_ops/`)

| File                               | Responsibility                                                                                                                                        |
| ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `dispatch.rs`                      | Top-level `dispatch_submission` router that maps each `Submission` variant to a handler                                                               |
| `turn_execution.rs`                | Per-turn orchestration shell that sequences state checks, safety, compaction, checkpointing, preparation, agentic-loop execution, and result handling |
| `turn_preparation.rs`              | Thread-state guard, safety validation, turn creation, and durable user-message persistence                                                            |
| `turn_compaction_checkpointing.rs` | Automatic compaction and undo-checkpoint helpers run before each turn                                                                                 |
| `turn_result_finalization.rs`      | Loop-result handling, response-transform hooks, assistant-response persistence, and failure finalization                                              |
| `control.rs`                       | Thread lifecycle commands: undo, redo, interrupt, compact, clear, new-thread, switch-thread, and resume                                               |
| `hydration.rs`                     | Lazy thread hydration from the backing store when a known external thread ID is first referenced                                                      |
| `persistence.rs`                   | Durable write helpers for user messages, assistant responses, and tool-call summaries                                                                 |
| `approval.rs`                      | Resume-from-approval flow after user consent is received                                                                                              |

### Submodule responsibilities

Caption: Responsibilities of startup submodules.

| Module         | File                          | Responsibility                                                           |
| -------------- | ----------------------------- | ------------------------------------------------------------------------ |
| `context`      | `src/startup/context.rs`      | Defines the startup hand-off structs and shared core runtime context     |
| `phases`       | `src/startup/phases.rs`       | Orchestrates each startup phase function                                 |
| `config_load`  | `src/startup/config_load.rs`  | Loads `settings.json` and configuration from the startup `EnvContext`    |
| `telemetry`    | `src/startup/telemetry.rs`    | Records fixed-label startup config-load outcomes                         |
| `channels`     | `src/startup/channels.rs`     | Wires REPL/signal/HTTP/WASM channels; configures the gateway channel     |
| `wasm`         | `src/startup/wasm.rs`         | Bootstraps WASM channel runtime; hot-wires it into the extension manager |
| `boot`         | `src/startup/boot.rs`         | Builds and prints the startup boot screen                                |
| `run`          | `src/startup/run.rs`          | Runs the agent loop and performs the coordinated shutdown sequence       |
| `unix_runtime` | `src/startup/unix_runtime.rs` | Owns Unix-only runtime wiring such as SIGHUP hot-reload setup            |

### Adding a new startup phase

1. Define a new `pub(crate) struct MyPhaseContext { … }` in
   `src/startup/context.rs`, or modify the existing hand-off structs there when
   the new phase reuses an existing context boundary.
2. Implement
   `pub(crate) async fn phase_my_step(prev: PreviousContext) -> anyhow::Result<MyPhaseContext>`.
3. Insert the call between the appropriate phases in `async_main()` in
   `src/main.rs`.
4. Update this table, the submodule map above, and the architecture
   overview in `docs/axinite-architecture-overview.md`.

### Context structs

Each context struct is defined in `src/startup/context.rs`, re-exported by
`src/startup/mod.rs`, and carries only the values needed by its downstream
phase.

Caption: Shared startup context structs.

| Struct                   | Produced by                          | Key fields                                                                                         |
| ------------------------ | ------------------------------------ | -------------------------------------------------------------------------------------------------- |
| `LoadedConfigContext`    | `phase_load_config_and_tracing_from` | `config`, `env_context`, `toml_path`, `session`, `log_broadcaster`, `workspace_import_dir`         |
| `BuiltComponentsContext` | `phase_build_components`             | `components`, `env_context`, `side_effects`, `log_broadcaster`                                     |
| `CoreAgentContext`       | `phase_tunnel_and_orchestrator`      | `components`, `config`, `env_context`, `active_tunnel`, `container_job_manager`, `prompt_queue`    |
| `AgentRunContext`        | `phase_tunnel_and_orchestrator`      | `core`                                                                                             |
| `GatewayPhaseContext`    | `phase_init_channels_and_hooks`      | all of the above plus `channels`, `session_manager`, `scheduler_slot`, `gateway_url`, `sse_sender` |

Every struct that carries `env_context` forwards the same startup snapshot; do
not recapture it in a later phase. Downstream consumers such as the hot-reload
manager and channel setup resolve environment-backed settings from that single
snapshot.

### CLI dispatch

`src/main_cli.rs` handles all non-agent subcommands before the startup pipeline
runs. `dispatch_subcommand` is called first; it returns `true` when a
subcommand was matched so `async_main` can exit without entering the startup
pipeline.

```plaintext
async_main()
  └─ dispatch_subcommand()       ← main_cli.rs
       ├─ dispatch_cli_tool_commands()
       │    ├─ dispatch_sync_command()
       │    └─ dispatch_async_command()
       │         ├─ dispatch_axinite_cli_command()
       │         └─ dispatch_local_async_command()
       └─ dispatch_agent_commands()
```

#### `Report<W>` output streaming

The read-only CLI commands (`doctor`, `status`, and their siblings) render
through `cli::report::Report<W>` instead of printing directly. `Report::new`
wraps an injected `std::io::Write`, and every `part` or `line` call flushes
immediately, so a slow later probe cannot hold back a diagnostic that has
already been produced. The `out!` and `outln!` macros forward to those methods.

Injection is what makes the commands testable: a command renders into a
`Report<Vec<u8>>`, and `into_string()` (test builds only) returns the exact
text it produced from a supplied environment snapshot. Production passes a lock
on standard output. A new command should take the same shape rather than
writing to standard output directly.

### Phase sequence

`main()` captures the startup `EnvContext` once, before the Tokio runtime
exists, and passes it to `async_main()`. `async_main()` then calls the
following phase functions in order. Each phase consumes the context struct
produced by the previous one.

Caption: Startup phase sequence.

| #   | Function                             | Input                                           | Output                                   |
| --- | ------------------------------------ | ----------------------------------------------- | ---------------------------------------- |
| 1   | `phase_pid_and_onboard`              | `&Cli`, `&EnvContext`, `&impl OnboardingRunner` | `(Option<PidLock>, EnvContext)`          |
| 2   | `phase_load_config_and_tracing_from` | `&Cli`, `&EnvContext`                           | `LoadedConfigContext`                    |
| 1–2 | `phase_onboard_and_load_config`      | `&Cli`, `&EnvContext`, `&impl OnboardingRunner` | `(Option<PidLock>, LoadedConfigContext)` |
| 3   | `phase_build_components`             | `&Cli`, `LoadedConfigContext`                   | `BuiltComponentsContext`                 |
| —   | `install_legacy_env_overlay`         | `&BuiltComponentsContext`                       | *(fills the legacy overlay)*             |
| 4   | `phase_tunnel_and_orchestrator`      | `BuiltComponentsContext`                        | `AgentRunContext`                        |
| 5   | `phase_init_channels_and_hooks`      | `&Cli`, `AgentRunContext`                       | `GatewayPhaseContext`                    |
| 6   | `phase_setup_gateway`                | `&mut GatewayPhaseContext`                      | *(mutates in place)*                     |
| 7   | `phase_print_boot_screen`            | `&Cli`, `&GatewayPhaseContext`                  | *(side effect)*                          |
| 8   | `phase_run_agent`                    | `GatewayPhaseContext`                           | `anyhow::Result<()>`                     |

`async_main()` calls `phase_onboard_and_load_config`, which composes phases 1
and 2 and hands configuration loading the snapshot that onboarding returned.
Keeping the composition in one function lets tests drive the same coordinator
the binary uses, so a regression that loaded configuration from the
pre-onboarding snapshot fails there instead of surviving untested.

Onboarding itself is abstracted by the `OnboardingRunner` trait. Production uses
`InteractiveOnboarding`, which runs the setup wizard only when
`check_onboard_needed` reports outstanding first-run work and otherwise returns
the original snapshot. Tests substitute an implementation such as
`ScriptedOnboarding`, which returns a snapshot carrying a provider credential
without a terminal. Both implementations return the `EnvContext` that startup
must continue from; that returned snapshot, not the ambient environment, is the
sole configuration input for the following phase.

Phases 1–4 are infallible or propagate configuration errors early so subsequent
phases can assume a fully valid environment. Phase 2 loads `settings.json` from
the snapshot's base directory; a missing file yields defaults, while an
unreadable or malformed one fails startup. `install_legacy_env_overlay` runs
after component construction and before the orchestrator phase; it copies the
snapshot's injected secrets into the legacy secret overlay for code that still
reads that overlay. The snapshot itself is not replaced.

#### `src/skills/bundle/`

| File      | Responsibility                                                                                                                                              |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`  | `validate_skill_archive` — validates a raw `&[u8]` ZIP payload and returns a `ValidatedSkillBundle`; `looks_like_skill_archive` — fast ZIP magic-byte probe |
| `path.rs` | `ParsedBundlePath::parse` — normalizes a raw ZIP entry name into `(root_name, relative_path, is_dir)` while enforcing RFC 0003 shape constraints            |

`ValidatedSkillBundle` carries `skill_name: String` and a
`Vec<ValidatedBundleEntry>`, where each entry exposes
`relative_path() -> &Path` and `contents() -> &[u8]`.

`SkillBundleError` enumerates all rejection reasons (`InvalidArchive`,
`InvalidTopLevelPrefix`, `MissingEntrypoint`, `ExecutablePayload`,
`UnsupportedFileType`, `DuplicatePath`, `EntryTooLarge`, `ArchiveTooLarge`,
`TooManyFiles`, `InvalidUtf8Text`, `ReadFailure`, and others).

#### `src/skills/registry/`

| File                | Responsibility                                                                                                                                                                                                                                                                                                       |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`            | `SkillRegistry` struct; public surface: `new`, `with_workspace_dir`, `with_installed_dir`, `discover_all`, `install_skill`, `prepare_install_to_disk`, `commit_install`, `commit_loaded_skill`, `cleanup_prepared_install`, `remove_skill`, `reload`, `has`, `find_by_name`, `count`, `skills`, `install_target_dir` |
| `discovery.rs`      | `discover_from_dir` — async directory scan with symlink rejection, cap enforcement, and load-failure tolerance                                                                                                                                                                                                       |
| `loading.rs`        | `load_and_validate_skill` — reads, validates, normalizes, gates, and constructs a `LoadedSkill`; also exports `compute_hash` and `check_gating`                                                                                                                                                                      |
| `materialize.rs`    | `materialize_install_artifact` — converts a `SkillInstallPayload` into an `InstallArtifact` (list of `(relative_path, bytes)` pairs); `write_install_artifact` — writes the artefact into a staging directory                                                                                                        |
| `staged_install.rs` | `prepare_install_to_disk` — creates a hidden staging directory, writes and validates the artefact, returns `PreparedSkillInstall`; `commit_install` — duplicate check then atomic rename; `cleanup_prepared_install` — removes the staging directory                                                                 |
| `removal.rs`        | `validate_remove`, `delete_skill_files`, `commit_remove`                                                                                                                                                                                                                                                             |

##### Skill location metadata (roadmap 1.3.3)

Two new types capture where a skill lives on disk and how its files are laid
out:

| Type                       | File                | Purpose                                                                                                         |
| -------------------------- | ------------------- | --------------------------------------------------------------------------------------------------------------- |
| `SkillPackageKind`         | `src/skills/mod.rs` | `SingleFile` — lone `SKILL.md`; `Bundle` — directory tree with support files                                    |
| `LoadedSkillLocation`      | `src/skills/mod.rs` | Canonical identifier, private runtime root, bundle-relative `SKILL.md` entrypoint, and package kind             |
| `LoadedSkillLocationError` | `src/skills/mod.rs` | Returned by `LoadedSkill::new` and `set_location` when the location identifier does not match the manifest name |

`LoadedSkill::new(LoadedSkillParts)` validates that the location identifier
matches the manifest name and that the entrypoint is bundle-relative before
constructing the skill. `set_location` enforces the same invariants when
location metadata is updated after construction (for example, during staged
install commit).

##### TestSkillBuilder and test_support module

`src/skills/test_support.rs` is compiled under
`#[cfg(any(test, feature = "test-helpers"))]`. It is available to unit tests
through `#[cfg(test)]` and is publicly exposed to integration tests when the
`test-helpers` feature is enabled. The module provides a fluent
`TestSkillBuilder` to reduce boilerplate in unit tests that construct
`LoadedSkill` instances. Use it whenever a test varies only a small number of
fields:

```rust
use crate::skills::test_support::TestSkillBuilder;

let skill = TestSkillBuilder::new("my-skill")
    .trust(SkillTrust::Installed)
    .keywords(&["deploy"])
    .build();
```

The builder defaults: version `1.0.0`, trust `Trusted`, source `/tmp`,
`max_context_tokens` `1000`, prompt `"Test prompt"`, hash `sha256:000`. A
`location` override is accepted via `.location(LoadedSkillLocation::new(...))`;
if omitted, the builder derives `SingleFile` from `/tmp/SKILL.md`.

Use `installed_bundle_fixture(...)` when a test needs a real installed bundle
rather than a hand-built `LoadedSkillLocation`:

```rust
pub async fn installed_bundle_fixture(
    entries: &[(&str, &[u8])],
) -> Result<InstalledBundleFixture, Box<dyn std::error::Error>>;
```

The helper builds an in-memory `.skill` ZIP archive, stages it through
`SkillRegistry::prepare_install_to_disk(...)`, commits it with
`SkillRegistry::commit_install(...)`, and returns the owning tempdirs, the
registry, and the loaded skill. Registry tests can assert the on-disk file set
directly; adapter tests can wrap the returned registry in
`Arc<RwLock<SkillRegistry>>` and drive the tool under test. This keeps
install-to-read tests on the same path as production without widening the
runtime API surface.

The helper returns an `InstalledBundleFixture`:

```rust
pub struct InstalledBundleFixture {
    pub _user_dir: tempfile::TempDir,
    pub _installed_dir: tempfile::TempDir,
    pub registry: SkillRegistry,
    pub loaded_skill: LoadedSkill,
}
```

Use the returned tempdirs to keep installed files alive for the duration of the
test, `registry` when a tool adapter needs the committed registry state, and
`loaded_skill` when a domain test needs direct access to the installed
`LoadedSkill`.

Use `build_bundle_archive(...)` when a test needs a deterministic in-memory
`.skill` archive but does not need a committed registry:

```rust
pub fn build_bundle_archive(
    entries: &[(&str, &[u8])],
) -> Result<Vec<u8>, zip::result::ZipError>;
```

Use `build_bundle_archive_from_entries(...)` when the test needs entry metadata
such as Unix permission bits:

```rust
pub fn build_bundle_archive_from_entries(
    entries: &[BundleArchiveEntry],
) -> Result<Vec<u8>, zip::result::ZipError>;
```

Use `build_bundle_archive_from_owned(...)` when a generated test case already
owns its path and content buffers:

```rust
pub fn build_bundle_archive_from_owned(
    entries: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, zip::result::ZipError>;
```

The helpers write the supplied archive paths and bytes into a ZIP bundle using
the same shared test archive writer as bundle install fixtures and return ZIP
failures to the caller. Integration tests can import them through the
`test-helpers` feature when they need byte-identical archive construction
across harness boundaries.

These archive builders are available only to unit tests or with the
`test-helpers` feature, and their `zip::result::ZipError` return type follows
the ZIP major version. Integration-test consumers that name or match this error
type must use a ZIP 9-compatible type and dependency requirement. This
compatibility boundary is limited to the feature-gated test helpers: normal
production APIs do not expose ZIP errors; bundle validation stores errors as
strings, and Office text extraction returns `Result<String, String>`.

##### Office archive entry selection

`src/document_extraction/extractors/office/archive.rs` is a private helper
shared by the PPTX and XLSX extractors. Its `ArchiveEntry` type pairs each
selected entry's decoded name with the entry's archive index. The two fields
have distinct roles and must not be conflated:

- The decoded name determines ordering. `collect_entries` sorts the selected
  entries by decoded name, so slide and sheet text is deterministic even when
  the archive stores entries in another order. Entries whose decoded names are
  equal keep their archive order because the sort is stable.
- The archive index identifies the entry when reading. `read_entry_texts`
  reopens each selected entry with `by_index`, never with `by_name`. ZIP 9.0.4
  decodes a name that is not valid UTF-8 through CP437, while `by_name` looks
  the decoded name's UTF-8 bytes up against the raw archive-name bytes. A
  decoded CP437 name can therefore fail a `by_name` lookup even though the
  entry exists, which would silently drop readable text; the retained index
  avoids that mismatch.

Selection is best effort. Both helpers skip entries whose header cannot be
read, whose name cannot be decoded, or whose content cannot be read as UTF-8,
so one damaged slide or sheet does not discard usable text from the others.
Empty extracted text is filtered out, and only a result with no text at all
raises the existing no-text error. Archive-open failures and the XLSX
shared-strings path keep their own error handling; they are not part of this
best-effort selection.

The regression tests in `src/document_extraction/extractors/tests.rs` exercise
both extractors at their public boundary. They build archives containing a raw
CP437 name, a valid UTF-8 sibling, and an entry whose text is invalid UTF-8,
then assert the exact combined output in decoded-name order. A CP437 fixture
must be patched into the raw header bytes; passing a Unicode string to
`ZipWriter::start_file` writes valid UTF-8 and does not exercise the decoder.

##### Scoped skill file reads (roadmap 1.3.4)

`src/skills/file_read.rs` owns the domain contract for `skill_read_file`.
Adapters must pass a loaded `LoadedSkill` and the requested bundle-relative
path into `read_skill_file(...)` rather than resolving filesystem paths
themselves.

The policy accepts only `SKILL.md`, files under `references/`, and files under
`assets/`. It rejects absolute paths, traversal, backslashes, nested
`SKILL.md`, unsupported roots, symlinks, non-regular files, and targets whose
canonical path does not remain under the loaded skill root. It also rechecks
metadata after opening the file to avoid replacement races.

The response model returns inline UTF-8 text for readable files. Unknown
skills, disallowed paths, missing files, invalid UTF-8, I/O failures, oversized
files, and binary assets use typed JSON payloads. Binary assets and oversized
files include non-inline metadata; they do not return base64 content in this
phase.

The built-in adapter is `SkillReadFileTool` in
`src/tools/builtin/skill_tools.rs`. It looks up the skill in `SkillRegistry`,
drops the registry lock before async file I/O, and serializes the domain
response into `ToolOutput::success(...)`.

##### rstest-bdd

`rstest-bdd = "0.5.0"` and `rstest-bdd-macros = "0.5.0"` (with
`compile-time-validation`) are `[dev-dependencies]` added for behavioural tests
introduced in 1.3.3 and extended in 1.3.4. They are used in
`src/agent/dispatcher/tests/skill_bundle_context_bdd.rs` to validate the
model-facing active-skill prompt contract and in
`src/tools/builtin/skill_tools/features/skill_read_file.feature` to validate
the model-facing bundled-file read behaviour. The `compile-time-validation`
feature causes the macro to verify that every step referenced in a `.feature`
file has a matching Rust step function at compile time.

See `execplans/1-3-3-persist-canonical-skill-roots-in-the-loaded-model.md` for
the full implementation history.

`SkillInstallPayload` is the staged-install input contract:

- `Markdown(String)` is for already decoded inline `SKILL.md` text.
- `DownloadedBytes(Vec<u8>)` is for bytes fetched from HTTPS URLs and may
  materialize as either raw `SKILL.md` content or a validated `.skill` bundle.
- `ArchiveBytes(Vec<u8>)` is for transports that have already committed to the
  `.skill` upload contract. It bypasses the raw-Markdown fallback, so a renamed
  Markdown file cannot be accepted as a browser bundle upload.

The web handler and model-facing install tool both use
`src/skills/install_source.rs` before constructing a `SkillInstallPayload`.
`non_blank_raw()` rejects missing or whitespace-only inline content while
preserving the original text for `SKILL.md` installs. `trimmed_non_empty()`
rejects missing or whitespace-only identifiers and returns the trimmed value
for URL, name, and slug fields. Multipart source fields use the same helper
semantics as JSON requests so whitespace-only `content`, `url`, `name`, and
`slug` fields do not create a second install source.

#### Staged install lifecycle

```plaintext
SkillInstallPayload          (Markdown | DownloadedBytes | ArchiveBytes)
        │
        ▼
prepare_install_to_disk()   creates .<uuid>/ under install_root,
        │                   writes artifact, validates SKILL.md
        ▼
PreparedSkillInstall        holds staged_dir, final_dir, name, LoadedSkill
        │
  ┌─────┴────────────────────────────┐
  ▼                                  ▼
commit_install()             cleanup_prepared_install()
  duplicate check              removes staged_dir (best-effort)
  atomic rename staged→final
  in-memory registry insert
```

On commit failure, callers must call `cleanup_prepared_install` as a
best-effort cleanup and log any cleanup errors with `tracing::warn!` before
returning the original commit error.

#### Web skill install handler

`skills_install_handler` accepts an Axum `Request` rather than a pre-extracted
JSON payload because it must branch on `Content-Type` before consuming the
body. JSON requests are parsed into `SkillInstallRequest`; multipart requests
are parsed with `Multipart::from_request` and must provide exactly one file
field named `bundle` with a filename ending in `.skill`.

Example request shapes:

```http
POST /api/skills/install
X-Confirm-Action: true
Content-Type: application/json

{"url":"https://example.invalid/deploy-docs.skill"}
```

```text
POST /api/skills/install
X-Confirm-Action: true
Content-Type: multipart/form-data; boundary=...

bundle=@deploy-docs.skill
```

Both request forms enforce exactly one source before fetch or staging. Browser
uploads become `SkillInstallPayload::ArchiveBytes`; URL downloads become
`SkillInstallPayload::DownloadedBytes`.

#### Gateway test builder

`TestGatewayBuilder` in `src/channels/web/test_helpers.rs` creates
`GatewayState` values for in-process handler tests and can also start a full
Axum gateway on `127.0.0.1:0` for HTTP-level integration tests. Skill tests use
the `skill_registry()` and `skill_catalog()` builder methods to install
temporary registry handles without constructing unrelated runtime subsystems.

```rust
let registry = Arc::new(RwLock::new(
    SkillRegistry::new(user_dir).with_installed_dir(installed_dir),
));
let (addr, _state) = TestGatewayBuilder::new()
    .skill_registry(Arc::clone(&registry))
    .start("test-token")
    .await?;
```

## 34. Borrowed newtypes for schema helper arguments

Three lightweight newtype wrappers in `src/tools/tool/schema_helpers.rs` make
schema and parameter helper signatures explicit without changing the string
values used in validation error messages.

Caption: Schema helper newtypes.

| Type            | Purpose                                                          |
| --------------- | ---------------------------------------------------------------- |
| `ParamName<'a>` | A JSON parameter key expected in tool input                      |
| `SchemaPath`    | A dot-separated location in a JSON schema                        |
| `ToolName<'a>`  | A registered tool identifier used as the root strict-schema path |

`ParamName<'a>` and `ToolName<'a>` are zero-cost wrappers over `&'a str`.
`SchemaPath` owns its path string so nested paths can be constructed while
descending through schema nodes. All three types implement `From<&str>` and
`From<&String>` so existing `&str` and `String` call sites continue to compile
unchanged. `ToolName` additionally converts into `SchemaPath` because the
strict-schema validator roots its path at the tool name.

Use these types in function signatures that previously accepted a bare `&str` or
`String` for a parameter name, schema path, or tool name. The types prevent
accidental argument transposition and make the intent of each parameter clear
at the call site.

`SchemaPath::child(segment)` returns an owned schema path representing the
child path `"<parent>.<segment>"`. Use this instead of manual string
concatenation when descending into nested schema nodes.

These types are re-exported from `src/tools/mod.rs` and are publicly available
as `crate::tools::{ParamName, SchemaPath, ToolName}`.

The lenient tool schema validator flows from `validate_tool_schema` through
`validate_tool_schema_at` to `validate_property_schema`. Property validation
dispatches object schemas to recursive validation at the property's path, and
array schemas to item validation. An array without `items` reports
`<path>: array property missing "items"`; item schemas recurse at the `items`
child path only when their type is `object`. Other item types remain
unconstrained.

Each level appends diagnostics as it validates, preserving the existing order:
required key errors precede that object's property errors, and nested errors
remain in the position of the property or item that produced them.

## 35. Spelling policy

Run the spelling gate with:

```bash
make spelling
```

`TYPOS_CONFIG_BUILDER_REVISION` in the `Makefile` pins the immutable upstream
commit for the `typos-config-builder` release (currently `v0.1.3`, commit
`c8a4f95d7cf7f6a1b7517f2775d122d47d5721eb`). Update it together with the
regenerated `typos.toml`, never on its own.

The single pinned `typos-config-builder gate` command enforces en-GB-oxendict
spelling across tracked text. It regenerates `typos.toml`, runs the pinned
Typos binary over the whole tracked tree, and enforces the shared phrase
corrections Typos cannot express. `make markdownlint` depends on the same
spelling gate.

The tracked `typos.toml` is regenerated on every run from the live shared
dictionary and the repository-specific `typos.local.toml` overlay. Never edit
generated entries by hand; add only narrow repository terminology to the
overlay. Because the dictionary is live, `typos.toml` must never be drift
checked in continuous integration.

The gate refreshes the untracked `.typos-oxendict-base.toml` cache only when
the authority is newer than the local copy; `.typos-oxendict-base.json` records
refresh metadata. A valid cache remains usable when the network is unavailable.

`.markdownlint-cli2.jsonc` sets `"gitignore": true`, so `markdownlint-cli2`
(and its `--fix`) skips files that `.gitignore` matches, as `mdtablefix --git`
already does. The tracked agent documents under `.claude/commands/` and
`.claude/rules/` stay in the lint set because `.gitignore` ignores `.claude/*`
and re-includes those two directories; keep any other local `.claude/` content
untracked and ignored. Check the effect with
`git ls-files -ci --exclude-standard`, which must list no Markdown file.

Keep repository exceptions narrow: preserve external APIs, formal names, wire
values and immutable fixtures without adding ordinary bare-word exceptions.

Continuous integration installs Nixie 1.1.0 and Merman CLI 0.7.0 before
validating the repository's Mermaid diagrams with `make nixie`.

## 36. HTML-to-Markdown conversion pipeline

`src/tools/builtin/html_converter.rs` converts HTML `http` tool responses to
Markdown in three stages:

1. **readability-js** extracts the main article, discarding navigation and
   other boilerplate.
2. **kuchikikiki** strips embedded-media placeholders from the extracted
   article content, then, once that content is converted to Markdown, parses
   the *original* raw HTML once more and shares that single `NodeRef` between
   two restoration passes: restoring an intro heading that extraction demoted
   out of the article body, and restoring figure captions that would otherwise
   be dropped.
3. **html-to-markdown-rs** renders the cleaned HTML as Markdown, between the
   media-removal and restoration passes above.

The two restoration passes deliberately share one parse of the raw document
instead of each re-parsing the same HTML; see the comment above the `document`
binding in `convert_html_to_markdown` for the rationale.

The pipeline sits behind the `html-to-markdown` cargo feature, which gates
`dep:html-to-markdown-rs`, `dep:kuchikikiki`, and `dep:readability-js`. It is
part of the default feature set. When the feature is disabled,
`convert_html_to_markdown` is a passthrough that returns the input unchanged.

Golden tests live in `tests/html_to_markdown.rs`, which loads fixtures from
`tests/test-pages/`: each fixture directory provides a `source.html` file and
the harness asserts the converter's output against the fixture's expectations.

## 37. Cancelling superseded pull-request runs

Every push to a pull request starts a fresh run of each gate. The run already
in flight is answering a question about a commit nobody will merge, and left
alone it holds a runner until it finishes, so the branch pays twice for one
answer. Every workflow a pull request can start therefore carries a concurrency
block:

```yaml
concurrency:
  group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.run_id }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}
```

Two halves matter, and each fails in a way nothing else would notice.

- **The group keys on the pull request.** A group built only from
  `github.run_id` is unique to one run, so it matches no predecessor and
  cancels nothing while reading exactly like a concurrency control; the run
  identifier is allowed only as the fallback after the pull request number,
  which gives each push, schedule and dispatch a group of its own. A constant
  group is the opposite failure: every open pull request shares one queue, and
  the first push anywhere cancels the gates running everywhere else.
- **Cancellation is conditioned on the event.** A literal
  `cancel-in-progress: true` reads as the stricter setting and is a regression.
  A push to `main`, a schedule, and a dispatch have no successor waiting, and
  the run on `main` writes the warm cache and records the coverage that no
  later run repeats.

`pull_request_target` workflows are out of scope. They run against the base
repository to carry a token, and the ones here automate pull-request
housekeeping rather than building, so cancelling one mid-flight is a hazard
with no minutes to win.

## 38. Test timeouts: the tiers this repository sets

Four independent timers can end a test run, and the canonical statement of how
they must be ordered lives in the `generate-coverage` README in
[`leynos/shared-actions`][shared-actions-coverage]. All four apply here, the
cargo watchdog only on the two lanes that use that action, and two of the four
were unset until this was written.

| Tier                     | What it bounds                     | Where it is set                      | Current value                                                                            |
| ------------------------ | ---------------------------------- | ------------------------------------ | ---------------------------------------------------------------------------------------- |
| Per-test `slow-timeout`  | one test process                   | `.config/nextest.toml`, all profiles | 300 s ordinary and schema-helper tests; 1,500 s per nested `trybuild` session; 5 s grace |
| Per-test, database       | one database surface process       | `.config/nextest.toml`, default, ci  | 2,400 s; 5 s grace                                                                       |
| nextest `global-timeout` | the whole test run                 | `.config/nextest.toml`, all profiles | 45 m                                                                                     |
| Cargo watchdog           | one `cargo` invocation, wall clock | `cargo-wait-timeout` on action steps | 4,200 s on the two action lanes, absent elsewhere                                        |
| Job `timeout-minutes`    | the whole job                      | job level                            | 90 m for the coverage lanes                                                              |

*Table: the timers that can end a run, innermost first.*

The Windows default lane is a separate path: it invokes the non-Unix startup
fixture with direct `cargo test`, not nextest. The nextest per-test and global
timers do not apply to that process; the Windows build job's 45 minute
`timeout-minutes` is its outer limit.

### What was missing

When this policy was first added, neither profile set a per-test allowance or a
whole-run budget. Nothing bounded a single test and nothing bounded the run, so
the only timer that ended a hang was the job's own at 90 minutes, which cancels
the run and discards the log that would have named the test. The failure then
reads as an infrastructure fault rather than as a hung test.

### Each profile carries its own budgets

This is repository policy, not a nextest requirement, and it is worth being
exact about the difference. A custom profile inherits `[profile.default]`, and
when a custom profile is selected nextest still consults
`[[profile.default.overrides]]`, applying a matching default override ahead of
the selected profile's own scalar setting. So a `ci` profile that declared no
budgets at all would not be unbounded; it would run under the default profile's.

The reason to repeat them is that `ci` is the profile that *includes* the
trybuild compile-contract binary the default profile excludes. The `coverage`
profile inherits from `ci` but excludes both required contract binaries from
instrumented runs; separate required jobs run them with the same feature
selections and the `ci` profile. The budgets that govern each workflow belong
beside the profile a reader selects rather than one section away.

All three therefore set a 300-second base allowance and a 45-minute whole-run
budget. The default and ci profiles each declare an explicit 300-second
override for `schema_helpers_ui`, then a 2,400-second override for
`db_surface_compile_contracts`, then the shared serial-group override that
allows the other nested `trybuild` sessions 1,500 seconds. Coverage inherits
the ci overrides.

### The compile-contract binaries are not ordinary tests

A trybuild session uses a shared generated project and `.lock` while it
prepares dependencies, compiles the selected fixtures, and runs them. Separate
nextest processes that enter preparation together wait on this shared resource,
and concurrent waiters can spend most of their timeout queued behind one
another. The required binaries are `tests/trybuild.rs` and
`tests/schema_helpers_ui/main.rs`, named `trybuild` and `schema_helpers_ui`.
Only `trybuild` invokes Cargo from inside a test. The schema-helper target
includes each accepted public call-site fixture as a module and calls both
fixture entry points from its `ui` test; Cargo compiles those bodies with the
integration target before nextest starts the test process.

`tests/trybuild.rs` also holds `a_nested_fixture_preparation`, the preparation
test the concordat NC-010 rule looks for (the name ends in
`nested_fixture_preparation`). It runs one small fixture, which pays for
trybuild's cold dependency build. `make prepare-nested-tests` runs it alone with
`cargo test`, which has no per-test timer, under the features of the nextest
run that follows. `make test-workspace` does so under every profile but
`default`, and both `compile-contracts` jobs do so before their nextest step.
The test runs again under nextest, warm, with the shared allowance. A cold
preparation has taken 1,496 seconds and a warm one 233 seconds.

`tests` does not run on a push, so the default leg of `coverage.yml` `coverage`
ends with `make warm-test-cache`, which compiles that lane's test binaries and
the nested project into main's Ubicloud compiler cache. The step may fail, and
stops after 20 minutes.

The `compile-contracts` test group sets `max-threads = 1`. The `default` and
`ci` overrides assign both required binaries to this group, and `coverage`
inherits the `ci` override. The serial group keeps contract processes from
overlapping; only the nested `trybuild` sessions need the shared project lock.
Ordinary tests stay in nextest's global group and retain the configured
parallelism. Workflow contracts check effective membership with the pinned
nextest runner and use a shared marker across the two fixture binaries: the
real configuration passes with four nextest slots, while removing serialization
produces an overlap failure. They also check that coverage omits both binaries
while keeping ordinary tests selected.

Fixtures are explicitly batched by purpose. Database surface fixtures share one
`TestCases` session; support and infrastructure fixtures share another. This
reduces repeated preparation while preserving per-fixture diagnostics. The
database and support sessions retain separate timeout budgets. PostgreSQL and
libSQL fixtures retain their feature gates, and the startup fixture remains
limited to non-Unix targets. The Windows `default` build lane executes
`startup_compile_contracts` so that platform-specific fixture is compiled
there. The schema-helper fixture bodies compile with `schema_helpers_ui`, and
both run from its one `ui` test.

The per-test timeout applies to the test process. For `trybuild`, nested Cargo
preparation, fixture compilation and execution all happen inside that process
and count towards its allowance: 1,500 seconds, or 2,400 seconds for
`db_surface_compile_contracts`. For `schema_helpers_ui`, the integration target
compiles before nextest starts the test timer; its `ui` test has the ordinary
300-second execution bound. Nextest's 45-minute global timer also starts with
the test run. It does not bound the Cargo build that precedes nextest,
including a coverage build; the configured Cargo watchdog and job limits remain
the outer bounds where those are present.

The source-discovered nested-compiler inventory uses calls to
`trybuild::TestCases` and must remain exactly `trybuild`. A separate pinned
required-contract inventory contains both `trybuild` and `schema_helpers_ui`;
workflow commands, profile exclusions and serial-group checks use that set so
the schema target remains covered after it stops invoking trybuild. Workflow
contracts require both binaries in the PR and baseline commands, and require
the baseline matrix to cover default, libSQL-only and all-features selections.
The default profile excludes `trybuild` but runs `schema_helpers_ui`; `ci` runs
both, and `coverage` excludes both while inheriting their group policy.
Contracts also check default-profile inheritance, CI override precedence, and
that ordinary tests stay outside the compile-contract group. The timeout probe
scales the periods down and verifies that schema-helper execution is terminated
at its ordinary 300-second bound while a `trybuild` test survives its
1,500-second allowance.

### Why the nested session needs 1,500 seconds

The figure comes from a cold cache, which is the state every branch starts in.
`trybuild` compiles the whole generated project's dependency tree inside the
test process, so that build spends a nextest per-test allowance the way an
ordinary test would spend it on assertions. Three runs on hosted runners
measured it:

| Run          | `db_surface_compile_contracts` | Test allowance | Outcome                                 |
| ------------ | ------------------------------ | -------------- | --------------------------------------- |
| 118844928700 | 900 s (killed)                 | 900 s          | timed out at 900 s on the first fixture |
| 117818957223 | 900 s (killed)                 | 900 s          | timed out at 900 s on the first fixture |
| 39579143288  | 1,137.6 s                      | 1,500 s        | passed, 362 s under the allowance       |

*Table: nested `trybuild` builds measured against the allowance in force. The
first two runs never got past the first fixture, so their duration is the
allowance that killed them; the third ran the session to completion.*

The third run is the one that settles the figure. It is a cold cache of the
same shape as the other two, and it took 1,137.6 seconds — 238 seconds beyond
the old 900-second allowance, and 441 seconds longer than the largest partial
build the first two runs had recorded before they were killed. A budget sized
from those partial measurements alone would still have failed this run.

The warm comparison is a pull-request run at a 99.92 % sccache hit rate, which
finished the same binary in 391 s. Nothing else about the test changed between
those runs, so the difference is the cache and not the fixtures.

`main` never seeds a warm cache for this job. `test.yml`'s `tests` job runs
`if: github.event_name != 'push'`, so the default leg exists only on pull
requests, and `coverage.yml`, which does run on `main`, excludes both
compile-contract binaries. A branch's first run of `Tests (default)` is
therefore cold however busy the repository is, and a budget sized against warm
runs fails every branch once.

1,500 seconds leaves 362 seconds after the measured cold run, which is 29
seconds less than the 391 seconds the warm run spent on the build and the
fixtures together — a narrower margin than it looks, and the reason the figure
should not be trimmed without a fresh measurement. It is also the figure commit
`730f6f7a` chose for `schema_helpers_ui` when that target carried the same
cold-cache problem, and it leaves 1,200 seconds below the 45-minute whole-run
budget, which is the ordering constraint this tier has to satisfy.

### The database-surface session needs 2,400 seconds

`db_surface_compile_contracts` is the one nested session given more. It takes
about 945 seconds on GitHub-hosted runners, but it exceeded 1,500 seconds on
`ubicloud-standard-4`, where its nested Cargo starts cold with no shared
target, so it alone is allowed 2,400 seconds: five minutes below the 45-minute
whole-run budget. Every other `trybuild` test keeps the 1,500-second allowance,
and the durable fix is tracked separately and is not part of this change.

### The values are pinned, not merely ordered

Everything above compares one figure with another, and every one of those
comparisons still holds when a figure is deleted or changed.
`tests/workflow_contracts/nextest_values_test.py` therefore pins the values
themselves, field by field, against the table at the top of this section.

`grace-period` is the clearest case, and it is the one that gave the contract
its name. All three profiles and each compile-contract override allow a
terminated test five seconds between `SIGTERM` and `SIGKILL`. Nothing compared
that figure: the ordering contract reads `period` and `terminate-after`,
because those two make up the per-test budget it compares, and the ceiling
requirement reads whatever grace period it finds and falls back to nextest's
ten-second default when it finds none. Deleting every `grace-period` in the
file therefore *raises* the computed requirement, leaves every assertion
passing, and doubles the wait a terminated test actually gets.

The 1,500-second and 2,400-second overrides are the next. The compile-contract
contract asks whether each `trybuild` allowance is *at least* its figure, which
is the right shape for its own question and says nothing about the value, so an
override raised to an hour would satisfy it while sitting above the 45-minute
whole-run budget that contains it: the run would end before the allowance could
be used. The number of overrides is pinned with it, three in `default` and
`ci`, because an extra one matching the same binaries would decide the
allowance in force by file order. And the whole-run budget is only ever
compared with the largest per-test allowance, so the documented forty-five
minutes could drift to fifty with nothing failing and this table left
describing a value the runner does not use.

The set of profiles is pinned too. Every assertion in this suite is
parametrized over `default`, `ci` and `coverage`, so a profile carrying looser
budgets would be selectable by `--profile` and read by none of them.

Each pinned table is compared whole rather than key by key, so a field added to
one fails as well as a field removed. An unrecognized field is not inert:
nextest ignores an unknown configuration key with a warning and runs anyway, so
a misspelled `grace_period` is a silently unset grace period.

### The runner's verdict, not only the file's text

Everything above reads `.config/nextest.toml` with `tomllib` and a
reimplementation of humantime's grammar. That is the right way to ask what the
file says, and it cannot ask whether nextest agrees, which is a different
question with a quiet failure behind it: an unknown configuration key is a
*warning*, after which nextest runs with that setting at its default. A
misspelled `grace_period` therefore parses, pins, orders and passes everywhere
above while the grace period in force is ten seconds rather than five.

`tests/workflow_contracts/nextest_boundary_test.py` closes that by handing the
real file to `cargo nextest show-config` under each profile and taking its
verdict. Two things are read, because the exit status alone answers only one of
them: that nextest loads the file, which catches a duration or a filterset the
reader accepts and the runner does not, and that it reports no ignored key,
which catches the misspelling. The second is proved rather than stated: the
same reading is run against a copy of the real file with every `grace-period`
misspelled, and it must report the warning while nextest still exits 0.

The run happens in a copy of
`tests/workflow_contracts/fixtures/nextest_boundary` rather than in this crate.
`show-config` resolves profile overrides against the test binaries the package
declares and refuses a filterset naming one that does not exist. The fixture
declares both compile-contract binaries, with multiple tests in each, plus an
ordinary `slow` binary. Its tests use an atomic marker file to make overlap a
behavioural failure. The workflow contract runs them with four nextest slots
under the real configuration, then removes the default and ci assignments and
requires the run to fail with the overlap diagnostic. It also checks group
membership under the default and ci profiles and with mutated inherited and
overriding configurations.

The copy is not tidiness. Cargo finds `.cargo/config.toml` by walking up the
directory tree and does not stop at a workspace root, so a fixture built in
place inherits this repository's linker configuration, which names mold. Only
the build lanes install mold, so the `Formatting` job that runs this suite
failed to link the fixture and the failure read as nextest refusing the
configuration. Built from a copy outside the tree there is no such file to
find: measured at five `-fuse-ld=mold` invocations in place and none from the
copy.

That copy has one session-scoped preparation boundary. The suite runs
`cargo metadata --format-version 1` once, then prepares the complete fixture
binary inventory with
`cargo nextest list --list-type binaries-only --message-format json`. One
1,200-second budget covers both commands, including their wait for the shared
Cargo package cache. Their JSON outputs live beneath that unique fixture copy;
every later probe passes both files, so it does not repeat Cargo metadata or
binary discovery. Each probe still supplies a configuration file, so mutated
and inherited configurations are loaded afresh. The 600-second probe watchdog
terminates only that command's process group and reaps its leader. A successful
preparation leaves its two bounded phase records in the fixture target's
`preparation-receipts` directory for gate diagnostics. The existing 30-minute
Formatting job cap still bounds the aggregate suite; the separate preparation
and per-probe limits do not claim that all probe maxima fit inside that cap.

The ordinary `slow` binary sleeps for thirty seconds, and it is what makes one
assertion behavioural rather than another reading. nextest runs it under a
`slow-timeout` built from the real configuration's own `terminate-after` and
`grace-period`, with the period cut to a second, and must terminate it. That
assertion fails if the real file loses `terminate-after`: without it nextest
marks a test slow, warns once a period, and lets it run to completion, so the
run passes and nothing is bounded.

The `Formatting` job installs `cargo-nextest` for this, pinned to the version
the coverage and test lanes install, and the contract asserts the versions
agree. Two versions in the tree would leave the contract certifying the file
for a runner nothing else runs, with both lanes green.

### The CV-005 contracts

The CodeScene coverage shape (one publisher, one pull-request lane, no token on
any surface a pull request reaches) is held by the shared `cv005-contracts`
library in `leynos/shared-actions`, not by a copy here.
`make test-workflow-contracts` runs it first, from the full commit in
`CV005_CONTRACTS_REF`, with this repository's parameters in
`.github/cv005.toml`. A fix to the library is a pin bump.

Four consequences shape `coverage.yml` and `codescene-coverage.yml`:

- The publisher grants `contents: read` at workflow level. A job that needs
  more, such as the Codecov OIDC upload, declares it itself, and the job that
  uploads to CodeScene carries `contents: read` alone.
- No publisher job and no `generate-coverage` step may carry `if:` or
  `continue-on-error`. The pinned CV-005 contract also rejects a condition on
  `coverage-gate`. A failed needed job fails the workflow directly; the
  successful roll-up records the upstream results when every dependency passes.
- Every publisher checkout sets `persist-credentials: false`.
- The pull-request lane may carry the pull-request guard and any declared
  `[[pairing]]` guards, which are AND terms. An OR with `workflow_dispatch`
  cannot be declared, so the lane has no dispatch.

The repository keeps the assertions that are policy rather than contract:
timeout ordering, `NEXTEST_PROFILE: coverage`, the database export, and the
runner shapes.

### The watchdog tier, and where it exists

Two lanes run the suite through the shared `generate-coverage` action:
`coverage.yml`'s `coverage-libsql` job, which writes the ratchet baseline, and
`codescene-coverage.yml`'s pull-request lane. The action runs `cargo` under a
wall-clock watchdog, so those two lanes have the third tier. Every other lane
runs `cargo llvm-cov nextest` from a `run:` step and has no watchdog.

Both action steps set `cargo-wait-timeout: '4200'`. The action's default of
1,800 seconds is below the 45 minute nextest whole-run budget, and it also has
to cover the instrumented build that precedes the run, so at the default the
watchdog would kill a slow but legal run before nextest could report it.

The value is derived from the required sum and checked against measurement.
Read through the jobs API, the action's "Generate coverage" step, which is the
whole `cargo` invocation, took 528 to 670 seconds on warm pull-request runs of
the coverage lane (runs 35988233996, 35910339332, 35990961297 and 36052946774),
and 1,549 seconds on the branch's first, cold run (35903120596). The slowest
`run:`-step invocation on `main` over the preceding six pushes was 1,194
seconds. The required sum is 3,965 seconds: the 2,700 second whole-run budget,
65 seconds of termination, and 1,200 seconds of work outside the run. So 4,200
seconds is that sum plus 235 seconds of headroom, and it sits 1,200 seconds
under the 5,400 second job ceiling.

The contract asserts the strict order nextest < watchdog < job on every action
step, since a tie lets the outer timer end the run before the inner one can
report. It also asserts that the watchdog covers the whole-run budget, its
termination allowance and the 20 minutes allowed for the work outside the run
(3,965 seconds today), and that it sits at least the 15 minute ceiling margin
below the job, so its message reaches the log before the job is cancelled.

The contract also refuses the watchdog where it would do nothing or apply by
accident: an action step left at the default, and a
`RUN_RUST_CARGO_WAIT_TIMEOUT` written where no step beneath it calls the
action. The budget is read as GitHub resolves it: the input first, then the
variable at step, job and workflow scope, the most specific declaration
winning. The suite-lane reading counts an action step with `use-cargo-nextest`
as a run, and counts runs per matrix leg. `coverage.yml` therefore has two
matrix-leg runs from `run:` steps and one separate `coverage-libsql` run
through the action.

### What the values are sized against

The 45 minute whole-run budget is a bound rather than a measurement. It has to
exceed the largest per-test allowance, the 2,400 second database-surface
session, and it does so with five minutes to spare.

The contract also refuses a step that names a suite command without plainly
running one. `if false; then cargo nextest run; fi` keeps the text and runs
nothing, so a reading that searched the whole `run` value would count the job
as a suite lane and hold it to a ceiling it does not need;
`cargo nextest run || true` runs the suite but discards its verdict. Neither is
judged as an invocation, and both are reported.

A suite command is matched as whole shell words, not as a text prefix.
`cargo nextest runbook` begins with the same characters as `cargo nextest run`
and runs no test, and `cargo nextest run --help` prints and exits, so a reading
matching on the prefix alone would report a lane for either. That is the
dangerous direction: a job whose only suite line is a probe would satisfy the
assertion that the suite runs somewhere while running no test, and the ordering
assertions below would all pass over a lane that does nothing. Both still name
a suite command, so both are reported as lines the reading cannot judge rather
than dropped silently.

A lane's runs are counted rather than detected. Two suite commands in one job
spend two whole-run budgets under one job timer, because nextest starts that
clock when tests begin and starts it afresh for the next run, so the ceiling
requirement is the per-run terms multiplied by the count with the per-job terms
added once. Counting per command rather than per step is what makes two runs in
one script read the same as two runs in two steps. Every lane here makes one
run, so the multiplier is unobservable through the workflows and is driven with
controlled values instead; the counts are also pinned by coordinate, because
deleting a suite command would otherwise lower the requirement while every
timing assertion still passed.

It also refuses a lane that runs the suite while tolerating its failure. Every
budget here is about when the suite is stopped and none of them says anything
about the verdict, so `continue-on-error` on the suite step or on its job
satisfies each of them while a failing suite leaves the job, or the workflow,
green. Both scopes are read because they differ in effect and in fix. Anything
but an explicit `false` is reported, an expression included: a contract that
cannot evaluate `${{ ... }}` must not certify the lane it guards. A job that
runs no suite step is not judged at all: the reading walks every job in every
workflow, and a documentation or lint lane allowed to fail discards no suite
verdict, so reporting it would name a line whose change would fix nothing.

Every ceiling carries at least fifteen minutes above its requirement rather
than merely reaching it, because a ceiling equal to the sum it contains cancels
the job at the moment nextest would have reported the overrun, and the report
is the only thing that makes an overrun actionable. That margin is a term of
the requirement rather than a rounding, so it cannot go missing unnoticed.

The 90 minute ceilings are unchanged, and the contract records why they hold:

| Lane                                     | Worst coverage step | Worst whole job | Outside the step | Run         |
| ---------------------------------------- | ------------------- | --------------- | ---------------- | ----------- |
| `coverage.yml` `Coverage (all-features)` | 900 s               | 1,085 s         | 185 s            | 33966708901 |
| `coverage.yml` `Coverage (default)`      | 856 s               | 1,031 s         | 175 s            | 34051006881 |

*Historical timing evidence from six successful runs of the pre-split
`coverage.yml` workflow; each run covered three matrix legs. The current
workflow has two `coverage` matrix legs and a separate `coverage-libsql` job.*

The requirement is the whole-run budget, plus a minute for nextest to
terminate, both taken once per run the lane makes, plus the build and the steps
either side of the suite, taken once for the job, plus the fifteen-minute
margin described above. Twenty minutes covers the build and the surrounding
steps with room for a cold compile, making the requirement about 81 minutes for
a one-run lane against ceilings of 90.

None of those runs was genuinely cold. One run is the coldest seen so far, not
a measurement of the cold case.

### The contract

`tests/workflow_contracts/timeout_ordering_test.py` asserts the ordering by
value over every job that runs the suite, in both the `.yml` and `.yaml`
extensions. It enumerates jobs that declare no ceiling, so a missing
`timeout-minutes` reads as a lane with no budget rather than as no lane at all,
and it holds every lane to the largest declared profile budget. The coverage
profile inherits the ci budgets and excludes both compile-contract binaries.

The per-test allowance it compares against is `period` multiplied by
`terminate-after`, not `period` alone, so an override that raised the
multiplier rather than the period is read at its real size. It is read over the
overrides nextest consults for the profile, which includes
`[[profile.default.overrides]]` and not only the profile's own: an inherited
override governs any test the selected profile's overrides do not name, so a
reading confined to the selected profile would understate the allowance in
force and certify an inherited allowance sitting above the whole-run budget.
The result is an upper bound rather than the allowance any one test receives,
because which override governs a test depends on a filterset this contract
cannot evaluate statically.

The per-binary reading that checks the nested-compiler allowance works the
other way. It takes the first override that names the binary, as nextest does,
rather than the largest, so `trybuild` reads as 2,400 seconds under `ci`, where
the database-surface override comes first. The check therefore compares 2,400
seconds against the 1,500-second requirement, and it passes.

Durations are read with the grammar `humantime` accepts, which is what nextest
deserializes them with: a sequence of components each carrying a unit, written
`300s`, `2h 37m` or `2h37m`. A reader taking a single component would reject
configuration nextest accepts and blame the file for it. The grammar was
measured against humantime 2.3.0, which is what the lockfile of the pinned
cargo-nextest release resolves, by compiling that parser and running the cases
through it. Naming the version matters: an earlier note here cited 2.4.0, which
is the newest release rather than the one `cargo-nextest@0.9.140` pins. A value
may carry a fractional part, and whitespace is tolerated around the point, so
`1.5m` and `1 . 5 m` are both ninety seconds. Whitespace inside the number is
ignored too, so `1 0s` is ten seconds and `1 2 . 3 4 s` is 12.34. The short
spellings `wk`, `wks`, `yr` and `yrs` are units alongside the longer ones. The
bare `0` is the one duration humantime reads without a unit, and it is the
exact text: its parser special-cases `0` before reading a character, so `" 0 "`
is refused and a reader that stripped whitespace first would accept a duration
nextest rejects. Case matters, so `m` is minutes and `M` is months.

A digit is `0` to `9` and nothing else. Python's `\d` matches every Unicode
decimal digit and `int` reads them, so a reader written with it returns three
hundred seconds for `\u0663\u0660\u0660s` and for the mixed `3\u0660\u0660s`,
both of which humantime refuses: its parser compares against `'0'..='9'`,
reporting "expected number at 0" for the run that opens with such a digit and
"invalid character at 1" for the run that does not. The mixed spelling is the
sharper case, because a reader that checked only its first character would
still accept it. That is the wrong direction for a contract, which would then
certify a configuration nextest cannot load.

Whitespace is the same lesson at a second class, and it runs the other way.
Rust's `char::is_whitespace` is the Unicode White_Space property; Python's `\s`
is that property plus U+001C to U+001F, the file, group, record and unit
separators, and `str.strip` and `str.split` carry the same excess. A reader
spelling its whitespace `\s` therefore skips a separator wherever it skips a
space. This reader did: `1\x1cs` read as one second, `\x1c45m` and `45m\x1f` as
forty-five minutes, and `1\x1d0s` as ten, all from text nextest refuses at
startup. The class is written out at three sites, the pattern, the trim and the
digit join, and the four spellings are refusal cases. The class itself is
pinned in both directions over the whole of Unicode, because a class that had
lost a genuine space would make this reader refuse configurations nextest
loads, and no refusal case would show it. The digit join is unreachable through
the reader while the pattern refuses a separator, so it is exercised directly
through the widest whitespace the class allows; it survives a mutation back to
`str.split`, and is written out anyway so that a later widening of the pattern
cannot turn a refusal into a silently different number.

The arithmetic is exact and in integers, because humantime's is: its parser
works in checked `u64` throughout and reports every failure as an overflow.
Which integer depends on the unit. A fraction of an hour or anything longer is
converted into whole *seconds*, so `0.000001h` is refused although its value is
a whole 3,600,000 ns, while `0.25h` is fifteen minutes. A fraction of a minute
or anything shorter is converted into whole nanoseconds, so `1.999999999s` is
accepted and `0.0000000015s` is not. A fraction of a nanosecond is refused
outright, whatever it spells, so even `1.0ns` will not load. The unit tables in
`nextest_units.py` are split by which of the two a unit is measured in, because
one table in nanoseconds cannot express the rule at the hour.

Four ceilings come with it, and they are different. A numeric literal must fit
the `u64` humantime reads it into, so `1000000000000000000000ns` is refused
even though its value in seconds is small. A fraction's own arithmetic is
checked, so `0.1000000000000000000s` overflows on the multiplication and
`1.00000000000000000000s` on the denominator, although both would fit as
durations. The accumulated seconds must fit the `u64` they are summed into, so
`18446744073709551615s` loads and one second more does not.

And the nanosecond remainder has a ceiling of its own, which is the one that
catches a reader summing into an unbounded integer. `add_current` opens with
`(out.subsec_nanos() as u64).add(nsec)?`, before any carry, so the remainder
held so far plus the component's nanoseconds must fit a `u64` by themselves.
Two values of `u64::MAX` nanoseconds carry the first to 18,446,744,073 seconds
and then overflow on the second. The duration they name, about 36.9 billion
seconds or some 1,169 years, is nowhere near the seconds ceiling; it is the
remainder that overflows, and it overflows first. That is exactly why checking
only the accumulated seconds afterwards reports a duration for text nextest
will not start under.

The reading was checked against the parser rather than against its
documentation: 4,016 generated durations, spanning every unit spelling,
fractions of up to twenty-one digits, values around the `u64` boundary and
humantime's tolerated whitespace, were run through both this reader and
humantime 2.3.0 compiled from the pinned release, and the two agreed on every
one.

The readings rest on `nextest_config.py`, `nextest_durations.py`,
`nextest_units.py`, `nextest_errors.py`, `timeout_budgets.py`, `suite_lanes.py`
and `suite_guards.py`, and are driven with controlled values in
`timeout_reading_test.py`, `duration_grammar_test.py`, `suite_lanes_test.py` and
`suite_guards_test.py`. Each reading takes what it reads rather than fetching
it: `suite_lanes_in` queries supplied workflow documents and `suite_lanes_of`
is the acquisition around it, which is how a lane that does not exist in this
repository can be put to the reading at all.

The nextest configuration is parsed with `tomllib` rather than matched as text.
A text match finds a key inside a comment, inside a `filter` string, or in a
table nextest never consults, and reports a budget the runner does not use. The
commented-out `global-timeout` is the case that matters most, because this
contract requires that tier to be present: a scraping reader would go on
reporting a budget somebody had switched off. `terminate-after` is optional,
and a `slow-timeout` without it marks a test slow and never stops it, so the
reading refuses that form rather than reporting one period as the budget. Every
table in `.config/nextest.toml` sets it explicitly, so no value here changes.

It also pins the condition each lane carries. A skipped step runs no suite, so
none of the budgets above says anything about it: `if: false` on the step or on
its job would leave a lane that looks bounded and is not, and so would a
plausible condition that quietly excluded the event the lane exists for. The
conditions are pinned by value rather than tested for falsity, because YAML
parses `false` to a boolean and enumerating falsy spellings would miss the
plausible ones anyway. `codescene-coverage.yml`'s lane is pull-request-only;
its workflow trigger and `REQUIRED_CONDITIONS` admit `pull_request`. Whitespace
is collapsed before comparison, so refolding a long condition is not a change;
dropping a clause is. The lane coordinates are compared both ways, so a lane
appearing without an entry fails too.

## 39. Front-end workspace

The browser UI is a SolidJS app in `web-src/`, built with Bun (the workspace
declares `bun >= 1.4.4` in `web-src/package.json`), so Bun is required for
front-end work. The gateway embeds the built output. See
`docs/solidjs-frontend.md` for the architecture, the stub runtime, and the
serving contract. CI uses Bun 1.4.4; use that version when refreshing the
embedded bundle so its output is reproducible. `frontend-install` consumes the
committed `web-src/bun.lock` with `--frozen-lockfile`.

The lint gate runs Biome, followed by Oxlint on application source, tests, the
mock backend, and lint scripts. Oxlint 1.82.0 supplies Unicorn's recommended
profile; `ai-deslop` 0.4.8 supplies the Deslop recommended rules.
`oxlint-tsgolint` 7.0.2004 provides type-aware linting. The native TypeScript
7.0.2 compiler is installed as `@typescript/native`, while the TypeScript 6.0.2
compatibility package remains under `typescript` for tools using its compiler
API. `bun run check:types` runs both compilers, including declaration checks;
`bun run check:types:6` runs the compatibility checks alone. The exact pins,
rule ownership, and permitted exceptions are recorded in
[ADR 0014](adrs/adr-0014-front-end-oxlint-plugins.md).

Formatting, type checking, semantic checks, tests, accessibility checks, and
Fluent validation remain separate scripts in `web-src/package.json`; the
following Make targets compose them for contributors:

| Target             | Effect                                                               |
| ------------------ | -------------------------------------------------------------------- |
| `frontend-install` | Install dependencies with `bun install --frozen-lockfile`.           |
| `frontend-build`   | Build the app and refresh the embedded copy the gateway serves.      |
| `frontend-verify`  | Run `frontend-build`, then fail if the embedded assets are stale.    |
| `frontend-check`   | Run formatting, lint, type, and semantic checks.                     |
| `frontend-test`    | Run `frontend-check`, then the unit and a11y suites and Fluent lint. |
| `frontend-full`    | Run the full verification chain, including Playwright.               |
| `frontend-stub`    | Start the daemon-free mock API and preview server on port 2020.      |

*Table: front-end Make targets.*

`frontend-stub` starts the mock API and Vite build watcher first. The preview
starts only after the watcher reports its initial `built in …` completion line.
If a child exits before that signal, or shutdown begins, the preview is not
started. The supervisor also monitors the preview after it starts. A preview
startup failure reports its cause; an unexpected child exit stops and waits for
the other owned children and returns a failure. SIGINT and SIGTERM stop the
owned children cleanly. See the stub runtime section of
`docs/solidjs-frontend.md` for its ports and lifecycle.

## 40. Test assertion helpers

The test sweep in PR `#463` centralized repeated assertion bodies and split
pure queries from their caller-reporting wrappers. Use these helpers instead of
hand-rolling the same checks.

### JSON round trips

`src/test_support.rs` provides two shared helpers:

```rust
pub(crate) fn assert_json_round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug;

pub(crate) fn assert_json_round_trip_with<T>(
    value: &T,
    is_same: impl FnOnce(&T, &T) -> bool,
)
where
    T: Serialize + DeserializeOwned + Debug;
```

`assert_json_round_trip` serializes `value`, deserializes it again and asserts
whole-value equality. `assert_json_round_trip_with` takes the comparison
closure for types that deliberately do not implement `PartialEq`; comparing the
deserialized fields (rather than re-serialized JSON) means a field that fails
to deserialize cannot hide behind an identical default encoding. That guarantee
is only as strong as the closure: it must compare every field whose
deserialized value matters, because a field it omits can be replaced by a
default without the assertion noticing. Both are `#[track_caller]`. Callers
that also pin the wire format should keep their own assertion on the serialized
string.

### Dispatcher status assertions

`src/agent/dispatcher/tests/pipeline/status_asserts.rs` holds the pure
`has_status` query plus four `#[track_caller]` wrappers over it:
`assert_thinking_status`, `assert_tool_started_status`,
`assert_tool_result_status`, and `assert_tool_completed_status`. The wrapper
keeps the failure pointing at the calling test while the query stays reusable.

### Shared integration assertions

`tests/support/assertions.rs` follows the same split. Pure queries such as
`first_tool_not_used`, `first_forbidden_tool_used`, `failed_tools` and
`matching_tool_results` return the offending value. `tool_order_violation`
returns an optional diagnostic message: `Some` describing the first ordering
violation, `None` when the order holds. The `assert_*` wrappers are
`#[track_caller]` and build the failure message. Prefer adding a query plus
wrapper pair over duplicating assertion bodies.

`src/agent/dispatcher/tests/auth.rs` uses the same shape for detection results.
`is_auth_detected` is the private query, checking that a result is `Some` and
that its name and instructions match the expectation; `assert_auth_detected` is
the `#[track_caller]` wrapper that panics with both the expected and actual
values when the query fails.

## 41. Unsafe code and audited boundaries

The unsafe-boundary contract forbids handwritten unsafe Rust in the root
workspace, the `fuzz` crate and designated safe crates. It confines generated
WebAssembly component ABI glue to reviewed `bindings` modules in fourteen
boundary crates. `pg-embed-setup-unpriv` is consumed as a published dependency,
so its platform FFI and process-control unsafe code is trusted dependency code
rather than in-tree boundary code.
[ADR 0015](adrs/adr-0015-audited-unsafe-boundaries.md) records the decision, and
[Rust boundary verification and unsafe inventory](rust-boundary-verification.md)
records the inventory and what Miri covers.

### The rule

- The root crate, `crates/ambient-fs`, the vendored `crates/hyper-rustls`, the
  `fuzz` crate and the standalone probe and verification crates under `tests/`
  set `[lints.rust] unsafe_code = "forbid"` in their manifests, which covers
  every target Cargo builds, now and in future. The library, binary and
  build-script roots of first-party crates also carry `#![forbid(unsafe_code)]`.
- The fourteen first-party component crates in Table 3 of
  [ADR 0015](adrs/adr-0015-audited-unsafe-boundaries.md) are boundary crates.
  The vendored `tools-src/telegram/patches/grammers-crypto` is exempt: it
  patches a dependency of `tools-src/telegram`, already declares
  `#![deny(unsafe_code)]` upstream, and is built inside that boundary crate's
  closure. A boundary crate sets `unsafe_code = "deny"` in its own
  `[lints.rust]` table and holds all generated bindings in `src/bindings.rs`,
  declared in `src/lib.rs` as:

  ```rust
  #[expect(unsafe_code, reason = "wit-bindgen component export ABI")]
  mod bindings;

  use bindings::{exports, near};
  ```

  `bindings.rs` holds `use super::GuestType;`, the `wit_bindgen::generate!`
  invocation, `export!(GuestType);`, and, where the crate has one, the 32-bit
  ABI round-trip module declaration described in the next bullet. Nothing else
  belongs there. Write guest logic in other modules and reach the generated
  items through the `exports` and `near` re-exports.
- A component crate may add Miri-checked ABI round trips as modules under
  `src/bindings/`, starting at `src/bindings/abi_round_trip.rs` and continuing
  in `src/bindings/abi_round_trip_*.rs` when one module would exceed the length
  limit. Each is declared in `bindings.rs` as
  `#[cfg(all(test, target_pointer_width = "32"))] mod <name>;`, and the
  contract requires every file under `src/bindings/` to be one of those
  declared modules. Together they play the host: they lower arguments as
  `cabi_realloc` would, call the generated `_export_*_cabi` shim, decode the
  return area, and call `__post_return_*`. They may contain `unsafe` and
  nothing that exports a symbol or relaxes a lint. List the crate in
  `MIRI_ABI_ROOTS` in the `Makefile`; the contract rejects a mismatch both ways.
  `tools-src/web-search` is the tool-world example and `channels-src/discord`
  the channel-world one.
- Prefer a safe dependency to a new unsafe block. `rustix` provides
  `openat2` and `geteuid`, `zeroize` provides zero-on-drop, and the
  `EnvContext` snapshot replaces `std::env::set_var`.

### Adding a crate

1. Add the crate and its entry to `INVENTORY` in
   `scripts/unsafe_boundaries/inventory.py`, choosing `SAFE` unless it hosts an
   ABI that has no safe form. Every inventoried crate, safe or boundary, needs
   its own row in Table 3 of `docs/adrs/adr-0015-audited-unsafe-boundaries.md`;
   a boundary row records `src/bindings.rs` in its "Unsafe permitted in"
   column, and a boundary with ABI round trips is also listed in
   `MIRI_ABI_ROOTS` in the `Makefile`. The contract accepts only the
   `wit-bindgen` component layout, so a boundary that is not a WebAssembly
   component also needs a new ADR and an extension of
   `scripts/unsafe_boundaries/` to check that layout, with a fault case in
   `_unsafe_boundary_faults.py` proving the new check fails when it is broken.
2. Give it the lint table and crate-root attribute for its role.
3. For a root-workspace member, add it to `[workspace] members`. For a
   standalone root, give it its own `[workspace]` table and add it to `exclude`
   if it lives inside a workspace's directory.
4. Run `make boundary-contract` and `make test-workflow-contracts`.

An unlisted manifest, a member the inventory does not name, and a crate whose
role disagrees with its manifest each fail those gates with a message that
names the crate.

### When the lint configuration layer lands

The estate lint table defines `unsafe_code = "forbid"` once for the workspace.
Safe crates then replace their `[lints.rust]` table with
`[lints] workspace = true`; the contract resolves both forms. Cargo rejects
`workspace = true` alongside local lint keys, so a boundary crate must never
inherit. It declares its own complete table: the workspace table with
`unsafe_code` lowered to `deny`. The contract requires that level and rejects
`workspace = true` there.

### Commands

| Target                   | Effect                                                                                         |
| ------------------------ | ---------------------------------------------------------------------------------------------- |
| `make boundary-contract` | Check the allow-list, then compile unsafe probes against scratch crate copies.                 |
| `make miri`              | Interpret the `ambient-fs` tests, the component crates' host tests, and their ABI round trips. |

*Table: unsafe-boundary Make targets.*

`make boundary-contract` writes logs to `target/unsafe-boundary-verification/`
and builds under `target/unsafe-boundary-contract/`. `make miri` needs the
`miri` component on the toolchain named by `MIRI_TOOLCHAIN` in the `Makefile`
(`rustup component add miri --toolchain nightly-2026-10-16`); only the
`Rust Boundaries` workflow's Miri job installs it in CI. A test that needs a
syscall Miri cannot model carries `#[cfg_attr(miri, ignore = "reason")]`, and
the reason appears in the Miri table of the verification document.

## 42. Monty helper: packaging, protocol, and proofs

`exec_code` runs Monty out of process. Three crates implement it, and only one
of them is allowed to link the interpreter:

| Path                        | Workspace | Role                                                                   |
| --------------------------- | --------- | ---------------------------------------------------------------------- |
| `crates/monty-protocol`     | member    | Framed JSON messages, bounded values, schema validation, denial codes. |
| `crates/monty-capabilities` | member    | Shared annotated selection kernel and bridge-contract tests.           |
| `crates/monty-helper`       | excluded  | The `axinite-monty-helper` executable that links Monty 1.6.0.          |

*Table: Monty crates and their workspace roles.*

`crates/monty-helper` carries an empty `[workspace]` table and
`rust-version = "1.98"`, because Monty does not build on the workspace MSRV of
1.95. It is therefore built and tested from its own directory, and
`cargo check --workspace` does not cover it. Its `.cargo/config.toml` pins
`-Zmin-recursion-limit=1024`; the repository-standard `-Zthreads=8` lowers
rustc's query-depth limit below what Monty's generated `strum` code needs. Do
not copy that setting into the parent workspace.

The parent never links `monty`. `src/tools/monty/` contains the parent side:

- `capabilities` resolves a request into an immutable, name-sorted table and
  pins each tool's `Arc` identity.
- `broker` answers guest callbacks: membership, identity, approval, hooks,
  schema, dispatch, sanitization, and size limits.
- `runner` supervises one helper process: admission, framing, deadline,
  termination, and reaping.
- `exec_code` is the public native tool.

The supervisor resolves the executable from `AXINITE_MONTY_HELPER`, then from
the parent executable's directory. The override must be an absolute path: a
relative value is refused, and because the override is consulted first an
invalid one does not fall back to the sibling search. `make install` depends on
`make install-monty-helper`, so the helper is staged before the parent binary
is installed into `CARGO_HOME/bin`; the Docker images copy both into
`/usr/local/bin`.

### Wire protocol

A frame is a four-byte unsigned big-endian length followed by exactly that many
bytes of UTF-8 JSON. The 256 KiB ceiling is checked before the payload buffer
is allocated, and zero-length, oversized, truncated, and trailing data are
rejected. JSON values are depth- and size-bounded. `PROTOCOL_VERSION` is
exchanged in `hello` and every `start_run`; a mismatch closes the channel.

Messages are `hello`, `start_run`, `host_call`, `resume_run`, `cancel_run`,
`guest_output`, and `terminal`. `terminal` carries a tagged outcome:
`completed`, `script_error`, `tool_error`, `runtime_crash`, `timeout`, or
`cancelled`. The parent rejects a callback for a foreign run, a replayed call
id, and a terminal for another run; the helper rejects a reply that does not
answer its own outstanding call.

### Focused commands

| Target                    | Effect                                                                  |
| ------------------------- | ----------------------------------------------------------------------- |
| `make test-monty-helper`  | Unit and framed end-to-end tests inside the helper package.             |
| `make test-monty-bdd`     | `rstest-bdd` scenarios for `exec_code` parsing and caller gating.       |
| `make test-monty-e2e`     | Real-process tests for execution, limits, and protocol integrity.       |
| `make release-monty`      | Build the parent and helper in release mode into one staging directory. |
| `make test-monty-release` | Run the staged acceptance suite and the staged `doctor` check.          |

*Table: focused Monty Make targets.*

`make test-monty-e2e` builds the helper first and passes its absolute path
through `AXINITE_MONTY_HELPER`; the tests never rely on ambient `PATH`.
`tests/support/monty.rs` holds the shared harness, including the stub tools and
the fake-helper frame writer used by the protocol tests. `make release-monty`
stages the pair together and `make test-monty-release` runs the process tests
against the staged binaries, so the deployment layout is exercised rather than
an override. It also runs the staged `axinite --no-db doctor`, which must report
`[pass] Monty helper` with the startup, tool-round-trip and callback-denial
timings under the tool limit.

Two hosted lanes cover the pair. The `monty-helper-tests` job in
`.github/workflows/test.yml` runs `make test-monty-helper` and `test-monty-e2e`
(the `tests` job already runs the behaviour scenarios); it takes
`ubicloud-standard-4` for a branch pull request and `ubuntu-latest` for a
scheduled run, a fork pull request, or Dependabot, matching the repository's
runner-placement rule. The `docker-build` job builds `Dockerfile.worker`, runs
the image's own `axinite --no-db doctor`, and requires the same pass line,
which exercises a permitted tool round trip and parent-mediated callback
mediation inside the shipped image rather than process startup alone.

The five `exec_code` integration crates and the `drift` bridge test are listed
in `dylint.toml`'s `[no_std_fs_operations] excluded_crates`. The integration
tests stage the out-of-workspace helper from a temporary path and read its
captured output, and the drift test reads both shared-kernel sources from the
repository root; none of those accesses has a parent-directory capability to
confine them. Each exclusion carries the same rationale next to the entry.

### Run signals

Every supervised run logs one structured line with `operation = "monty.run"`,
the run id, a bounded `outcome` category and `elapsed_ms`. Runtime crashes and
post-dispatch delivery failures log at `error`, other failures at `warn`, and
expected guest outcomes at `info`. Spawn failures carry the I/O error kind,
helper exits carry the exit code. Helper stderr is drained but never logged:
its contents are untrusted, so only the byte count is recorded at `debug`.
Broker denials log the tool name, denial code and callback index at `info`;
arguments are never logged, and a guest-supplied name that is not selected is
replaced by `<unselected>`.

With the `metrics` feature enabled, the same events record `axinite.monty.runs`
(labelled by outcome), `axinite.monty.run_duration_ms`,
`axinite.monty.admission_rejections`, and `axinite.monty.broker_denials`
(labelled by denial code). Run ids and tool names never become metric labels.

### Proofs

`crates/monty-capabilities/src/kernel.rs` is the sole annotated executable
kernel. Both `crates/monty-capabilities/src/lib.rs` and
`verus/monty_capabilities.rs` include that file. Production imports
`verus_builtin_macros::verus` from the Verus source revision recorded in
`tools/verus/VERSION`; Cargo's macro erases proof-only material, while the
pinned verifier checks it. The Git revision, lockfile source, and verifier pin
are checked together. This avoids a hand-maintained executable mirror and any
custom line-stripping scheme.

The selection loop processes an immutable row sequence. Each row records
availability, caller request membership, and schema validation. Its invariant
says the output equals the selected indices in the prefix already processed.
Verus proves exactness, soundness, completeness, and strict index order for
every representable slice length, without a 64-row bound. The parent adapter
still limits its canonical name-sorted table to 64 entries for the callback
bitmask, rejects duplicate names, and maps selected indices back to the already
pinned tool entries. Repeated row values remain distinct positions in the pure
kernel.

`crates/monty-capabilities/tests/drift.rs` uses Rust syntax parsing to check
that both entrypoints include the complete shared kernel and that production
scaffolding stays within the declared shape. It rejects trust escapes,
conditional substitutions, and pin mismatches; negative controls exercise the
rejection paths. These checks bind the shared source to both compilation paths.
They do not prove that the parent computed row facts correctly or that its
index-to-object mapping is correct; properties and adapter tests cover those
contracts. Run `make install-verus`, `make install-z3`, then `make verus`;
`VERUS_PROOF_FILES` includes the tooling smoke file and Monty kernel. The
bitmask lemmas state bit-vector preconditions explicitly because Verus does not
unfold their spec wrappers for the bit-vector tactic.

Run `make test-monty-proof-mutations` for the executable proof negative
controls. It verifies a positive baseline, then mutates eligibility, indexing,
loop bounds, progress, and return behaviour in temporary copies of the shared
source. The driver overrides both `VERUS_PROOF_FILE` and `VERUS_FLAGS`: outer
Make invocations export their default proof list, which would otherwise cause a
child to verify the unchanged originals. Each mutation must reach verification
and fail an obligation; a parse error or unavailable tool is not sufficient.
Formal CI runs this target after `make verus`; ordinary Cargo tests ignore the
prover-dependent test. The shared kernel is reusable by other ordered
projections over supplied boolean facts; callers remain responsible for
validating and preserving those facts.

The erasure macro is a compile-time dependency pinned by Git revision because
it must match the verifier release, rather than an independently moving crate
version. A verifier upgrade must update the macro revision and lockfile
alongside the pin, then run the bridge and mutation tests. Keep the Rust 1.95
MSRV check: the macro must erase annotations on that compiler too.

## 43. Typed extension setup and endpoint bindings

Setup is split into a pure planner, a sealing service, and a store port, so
policy stays testable without I/O and both database backends share one contract.

| Layer            | Location                                                                                                     | Responsibility                                                                                                 |
| ---------------- | ------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| Domain values    | `src/extensions/setup/model.rs`                                                                              | Declarations, operations, validated URLs. No `Debug` or `Serialize` path prints a value.                       |
| Validation       | `src/extensions/setup/endpoint.rs`                                                                           | Offline HTTPS URL policy; no DNS and no provider call.                                                         |
| Planner          | `src/extensions/setup/policy.rs`                                                                             | `plan_setup(declarations, operations)` → ordered effects; rejects an invalid batch before any write.           |
| Manifests        | `src/extensions/manager/setup_manifest.rs`                                                                   | `normalize_tool_setup`/`normalize_channel_setup` translate legacy and typed declarations; rejects mixing both. |
| Records and port | `src/extensions/setup/binding.rs`                                                                            | Scoped ciphertext records plus the dyn/native repository pair.                                                 |
| Provider port    | `src/extensions/setup/provider.rs`                                                                           | `SetupProviderValidator`: validates planned effects after planning and before any write; never writes.         |
| Provider adapter | `src/extensions/adapters/telegram_provider.rs`                                                               | Telegram token normalization and validation; the only setup path that makes an outbound provider request.      |
| Sealing port     | `src/extensions/setup/service_crypto.rs`                                                                     | `BindingCrypto` trait: seal and authenticate bytes without owning record policy.                               |
| Service          | `src/extensions/setup/service.rs`                                                                            | Seals with associated data, deletes, and derives `Configured`/`Missing`/`Stale`/`Corrupt`.                     |
| Adapters         | `src/db/endpoint_bindings/`                                                                                  | PostgreSQL and libSQL implementations selected by the `Database::endpoint_binding_repository` methods.         |
| Manager          | `src/extensions/manager/setup_{schema,readiness,planning,apply,effects,grant,result,activation,generate}.rs` | Reads declarations, executes effects, reports per-field outcomes, and gates activation.                        |

### Provider validation boundary

`SetupProviderValidator` has two phases. `normalize` runs before planning and
receives the submitted operations, including endpoint `set` operations that
carry a URL; it may rewrite only fields owned by the named extension, so an
adapter for one provider cannot alter another extension's value that happens to
share a field name. `validate` runs after `plan_setup` and before the first
effect, and receives the complete ordered effect list, including
`ReplaceEndpoint` effects that carry the validated URL. The shipped Telegram
validator inspects only the `telegram_bot_token` `WriteSecret` effect and does
not use endpoint values. Adapters live under `src/extensions/adapters/` and are
the only setup path that makes an outbound provider request; they must not log,
return, or persist endpoint values. An `Unavailable` error stops the submission
before any write, and a definitive refusal is reported with the value-free
`TOKEN_REJECTED_CATEGORY`.

To add a provider validator, implement the port in a new adapter module, keep
its field names, constants, HTTP client and status mapping inside that module,
and inject it through `ExtensionManagerConfig::provider_validator`.
Configuration also requires `env_context`; test fixtures use
`NoopProviderValidator` and an isolated `EnvContext`.

`ExtensionManager::apply_setup` returns `SetupApplication`, whose outcomes are
`Stored`, `Kept`, `Cleared`, `Failed`, `Indeterminate`, or `Skipped`, alongside
a snapshot re-read from the stores. When that re-read (or the later readiness
recomputation) fails, the response sets `readiness_known: false` instead of
presenting `ready: false` as a definite answer. A completed submission carries
a value-free `CompletedOutcome`; the web handler renders its user-facing
sentence, as it does for the rejected and partial kinds. The transport never
echoes an endpoint value: `ExtensionSetupSubmitResponse` has no field for one,
and the status types carry only names and states.

Each record is sealed with AES-256-GCM under a per-record HKDF-SHA256 salt. The
associated data is length-prefixed over the domain tag, user, extension,
endpoint name, kind, envelope version, and validation policy version, so a row
cannot be transplanted between scopes, kinds, or policies. Bumping the envelope
or policy version reports the stored row as stale rather than silently
reinterpreting it.

### Reusing the service for a new endpoint kind

1. Declare the field in the manifest with
   `{"type": "endpoint", "name": …, "kind": …}`; `kind` stays declarative and
   must not trigger discovery.
2. Keep validation offline in `endpoint.rs`; a new rule that changes accepted
   URLs must bump `ENDPOINT_VALIDATION_POLICY_VERSION`.
3. Reuse `EndpointBindingService` unchanged. The scope, associated data, and
   status derivation are not per-kind.
4. Add cases to `src/extensions/setup/binding_contract.rs` so both backends
   execute the same assertions.

### Wiring satellite stores from the database port

`Database::secrets_store` and `Database::endpoint_binding_repository` build a
backend's satellite ports — the encrypted secrets store and the confidential
binding repository — from the connection the backend already owns. The app
builder does not capture a pool or shared handle: `init_secrets` asks the
connected or injected `Arc<dyn Database>` for both, and a deployment without a
database degrades explicitly (no secrets store, no endpoint service) rather
than panic. Every `Database` wrapper that should expose these stores must
forward both methods to the database it wraps; the blanket dyn/native adapter in
`src/db/forwarders.rs` does, and `src/app/tests.rs` covers the
injected-database path.

### Setup serialization is process-local

`apply_setup` and removal cleanup share a per-(user, extension)
`tokio::sync::Mutex`. That lock serializes only the current process: a second
application instance can still race the same scope. Multi-instance deployments
need database-level serialization (a row lock, advisory lock, or equivalent)
around setup writes and scope cleanup before they can rely on the same
guarantee.

### Conditional credential creation

`SecretsStore::create_if_absent` writes a credential only when its key has no
live row, and returns `None` when an existing row was left untouched. The
default implementation is a check-then-create for simple stores; the PostgreSQL
and libSQL stores override it with one conditional statement
(`ON CONFLICT … DO NOTHING`, or an expiry-aware `DO UPDATE … WHERE`) so the
presence check and the write cannot interleave with a concurrent writer. A row
whose expiry has passed is not live and is replaced. Auto-generated setup
credentials depend on this contract: re-applying setup must not rotate a value
the user already has, but must replace an expired one. A new backend
implementation must satisfy the same three rules, which
`src/secrets/store/conditional_tests.rs` runs against both persistent backends.

### Source-drift digests and line endings

`verus/bridge/endpoint_setup.bridge.json` records SHA-256 digests of the
production files its refinement mapping names, and
`mapped_sources_match_the_reviewed_bridge_record` fails when a digest no longer
matches. Regenerate the digests in the same commit as any mapped-file change,
after reviewing the representation mapping in `verus/README.md` and re-running
the proof; a refreshed digest on its own is not refinement evidence, which is
why the record also names the mapping each digest belongs to. The mapped files
are pinned to LF in `.gitattributes` because the digest is computed over the
checked-out bytes: a CRLF checkout would change every digest and fail the drift
check for a reason unrelated to the change. Add a mapped path to
`.gitattributes` whenever it is added to `MAPPED_FILES`.

### Tests and fixtures

- `src/extensions/manager/setup_tests.rs` installs a synthetic tool manifest
  with one credential and two endpoints and never contacts the endpoint.
- `src/channels/web/server/tests/extensions_setup.rs` drives the HTTP contract
  through a real router and asserts nothing echoes a submitted URL.
- `tests/e2e/scenarios/test_endpoint_setup.py` runs the real handlers and a
  real database, including a restart, for both UI variants. Build its
  virtualenv outside the worktree (see `tests/e2e/CLAUDE.md`), because
  `make interrogate` scans `tests/`.
- `.config/nextest.toml`'s `db_surface_compile_contracts` bound can expire
  under a saturated compile-admission queue; treat that as a scheduling
  outcome, not a contract failure.

### Endpoint setup proofs

`verus/endpoint_setup.rs` models three bridge properties, recorded in
`verus/bridge/endpoint_setup.bridge.json`:

- **P1 — planner partition and conservation:** every accepted operation
  produces exactly one effect in submission order, and a rejected batch
  produces none.
- **P2 — application locality:** applying an effect changes only its own key,
  and clearing an absent binding is idempotent.
- **P3 — readiness projection:** readiness combines the auth requirement and
  the declarations; endpoints are always checked and the reported status never
  depends on a payload.

Run the proof with `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`; the
shared smoke proofs stay under `make verus`. A change to any file named in the
record's `mapped_files` must update the refinement mapping in `verus/README.md`
and the recorded digests in the same commit; the drift test fails otherwise.

[shared-actions-coverage]: https://github.com/leynos/shared-actions/blob/main/.github/actions/generate-coverage/README.md
[actions/runner-images#13518]: https://github.com/actions/runner-images/issues/13518
[actions/runner-images#13045]: https://github.com/actions/runner-images/issues/13045
[macos-26 changelog]: https://github.blog/changelog/2026-02-26-macos-26-is-now-generally-available-for-github-hosted-runners/
