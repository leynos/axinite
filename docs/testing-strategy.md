# Testing strategy

This guide explains how axinite approaches test design and validation across
local development, continuous integration (CI), scheduled runs, and targeted
manual checks.

## 1. Purpose and operating principles

The repository uses several complementary layers rather than one monolithic
test command:

- fast local checks for everyday development;
- deterministic Rust test suites for host, tool, safety, and persistence
  behaviour;
- browser-level end-to-end (E2E) tests for the web gateway;
- feature-matrix and platform CI runs that catch backend and operating-system
  drift;
- coverage and regression-enforcement workflows that keep quality from eroding
  between fixes.

The strategy aims to keep the default path practical for contributors while
still giving maintainers stronger suites for riskier changes.

## 2. Test design in day-to-day development

### 2.1 Default expectations

The default repository expectation is that testable changes ship with
corresponding automated coverage.

- Bug fixes are expected to add regression coverage. The PR workflow enforces
  this for fix-style pull requests through
  `.github/workflows/regression-test-check.yml`.
- Shared test setup in Rust is commonly factored through `rstest` fixtures.
- Deterministic fixtures are preferred over live external dependencies where
  practical.

### 2.2 Keep the default suite self-contained

Normal local test execution should not require external infrastructure.

- The default `cargo test` and `make test` path is expected to work without a
  live PostgreSQL instance.
- Tests that genuinely require external services are expected to declare that
  explicitly, typically through feature-gated integration tests.
- `scripts/check-boundaries.sh` includes a repository-level check that files in
  `tests/` which connect to PostgreSQL or depend on `DATABASE_URL` are gated
  behind `#![cfg(all(feature = "postgres", feature = "integration"))]`.
- The same boundary check also rejects silent skip patterns in tests. The
  intended model is explicit feature gating, not hidden early returns when a
  dependency is missing.

### 2.3 Test shapes used in the repository

The repository uses several recurring test forms.

Table 1. Main test forms and where they fit.

<!-- markdownlint-disable MD013 -->
| Test form                       | Typical location                                            | Primary purpose                                                                    |
| ------------------------------- | ----------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| Unit tests                      | inline `#[cfg(test)]` modules under `src/`                  | Verify small behaviour, invariants, and edge cases close to the implementation     |
| Integration tests               | `tests/*.rs`                                                | Exercise public runtime behaviour across modules                                   |
| Feature-gated integration tests | `tests/*.rs` with PostgreSQL or other external dependencies | Exercise paths that require backend-specific or service-specific setup             |
| Browser E2E tests               | `tests/e2e/`                                                | Validate the web gateway and user-visible flows against a live binary              |
| Trace-driven end-to-end tests   | Rust tests backed by `tests/fixtures/llm_traces/`           | Replay deterministic agent loops without calling a live large language model (LLM) |
| Channel/tool-specific tests     | standalone crates such as `channels-src/telegram/`          | Verify extension and channel behaviour outside the root crate                      |
<!-- markdownlint-enable MD013 -->

### 2.4 Determinism-first test assets

Two deterministic strategies appear repeatedly in this repository.

- Python/Playwright E2E scenarios run against a real axinite binary but use a
  mock LLM server rather than a live provider.
- Rust end-to-end and replay tests use canned trace fixtures under
  `tests/fixtures/llm_traces/`, organized into `spot/`, `coverage/`, and
  `advanced/` categories.

The trace-fixture system exists to exercise the agent loop, tool dispatch, and
context accumulation without external model variance. The browser E2E suite
uses the same principle at the HTTP and DOM layer: real runtime, fake upstream
provider.

### 2.6 Routine and heartbeat test helpers

The `tests/support/routines.rs` module provides shared helpers for E2E tests
that exercise the routine engine and heartbeat runner. These helpers are gated
behind the `libsql` feature and use `TraceLlm` for deterministic execution
without live LLM calls.

#### `create_test_db() -> Result<(Arc<dyn Database>, TempDir), Box<dyn std::error::Error>>`

Creates a temporary libSQL database with migrations applied. Returns the
database handle and the temporary directory (to keep the database file alive
for the duration of the test). Errors are propagated with `?` rather than
panicking, allowing tests to use `.expect()` with a descriptive message.

#### `create_workspace(db: &Arc<dyn Database>) -> Arc<Workspace>`

Creates a workspace backed by the test database. The workspace is used by
routine engine and heartbeat tests for persistence.

#### `make_routine(name: &str, trigger: Trigger, prompt: &str) -> Routine`

Factory function for creating a `Routine` with sensible defaults for tests.
Sets up a lightweight action with the given prompt and trigger configuration.
All guardrails use permissive defaults (no cooldown, max 5 concurrent).

#### `make_test_incoming_message(content: &str) -> IncomingMessage`

Builds a minimal `IncomingMessage` for event-trigger tests. The message has a
unique ID, default user/channel values, and the provided content.

#### `make_minimal_engine(trace: LlmTrace, db: Arc<dyn Database>, ws: Arc<Workspace>) -> (Arc<RoutineEngine>, Receiver<OutgoingResponse>)`

Builds a minimal `RoutineEngine` from a `TraceLlm` and returns both the engine
and the notification receiver. This allows tests to receive routine completion
notifications without duplicating engine construction.

#### `SystemEventSpec<'a>`

Describes a system event to be emitted in tests. Used with
`assert_system_event_count` to verify that system event triggers fire correctly.

#### `register_github_issue_routine(db: &Arc<dyn Database>, engine: &RoutineEngine) -> Routine`

Helper for system event tests that registers a GitHub issue-opened routine with
a filter for the `leynos/axinite` repository.

#### `assert_system_event_count(engine: &RoutineEngine, spec: SystemEventSpec<'_>, expected: usize, msg: &str)`

Asserts that emitting a system event fires the expected number of routines.
Used in table-driven tests for system event trigger matching and filtering.

#### E2E test writing patterns

When writing E2E tests for routines:

1. Use `create_test_db().await.expect("...")` to set up the database.
2. Use `create_workspace(&db)` to get a workspace.
3. Use `make_minimal_engine(trace, db.clone(), ws)` to get an engine.
4. For event-trigger tests, use polling loops rather than fixed sleeps:

```rust
// Poll for routine completion with timeout
let mut attempts = 0;
let max_attempts = 50;
loop {
    let runs = db.list_routine_runs(routine.id, 10).await.expect("...");
    if !runs.is_empty() {
        break;
    }
    attempts += 1;
    assert!(attempts < max_attempts, "Routine did not complete within timeout");
    tokio::time::sleep(Duration::from_millis(10)).await;
}
```

This pattern provides deterministic synchronization without arbitrary delays.

### 2.5 Manual and ignored tests

Some tests are intentionally excluded from the default path because they need
manual setup or environmental control.

- `tests/sighup_reload_integration.rs` is marked `#[ignore]` and documents the
  explicit manual setup needed before running it.
- `tests/heartbeat_integration.rs` documents its ignored/manual invocation
  pattern.
- Browser scenarios can be run one file at a time for focused debugging.

The repository therefore distinguishes between:

- default suites that should run in normal development and CI;
- optional focused suites for subsystem work;
- manual or ignored tests for specialized validation.

## 3. Local test execution

### 3.1 Standard local commands

The `Makefile` is the primary local execution surface.

Table 2. Core local validation commands.

<!-- markdownlint-disable MD013 -->
| Command                  | Purpose                                                                                                                  |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------ |
| `make check-fmt`         | Check Rust formatting for the root workspace and the GitHub WebAssembly (WASM) tool crate                                |
| `make typecheck`         | Run `cargo check` across default, libSQL-only, and all-features host configurations                                      |
| `make lint`              | Run `cargo clippy` with warnings denied across the same feature matrix                                                   |
| `make test`              | Build the GitHub WASM tool, run `cargo nextest run --workspace`, and run the GitHub tool crate tests                     |
| `make all`               | Run `check-fmt`, `typecheck`, `lint`, and `test` together                                                                |
| `make test-matrix`       | Run a broader host test matrix, including default, libSQL-only, and explicit `postgres,libsql,html-to-markdown` coverage |
| `make test-cargo`        | Use plain `cargo test` instead of `cargo-nextest` for harness comparison                                                 |
| `make test-matrix-cargo` | Run the broader matrix with `cargo test` rather than `cargo-nextest`                                                     |
<!-- markdownlint-enable MD013 -->

The developer guide remains the canonical reference for prerequisites and
tooling setup needed before these commands succeed.

### 3.2 Local bootstrap path

`scripts/dev-setup.sh` provides a one-shot bootstrap path for a fresh checkout.
It:

- installs the `wasm32-wasip2` target;
- ensures `wasm-tools` is available;
- runs `cargo check`;
- runs `cargo test`;
- installs the repository git hooks.

This script is intentionally oriented toward a contributor machine that does
not yet have Docker, PostgreSQL, or any other external service configured.

### 3.3 Focused local execution

The repository supports narrower execution when only one surface needs
attention.

- `cargo test test_name` runs a specific Rust test by name.
- `cargo test --manifest-path channels-src/telegram/Cargo.toml -- --nocapture`
  exercises the Telegram channel crate directly.
- `cargo test --all-features wit_compat -- --nocapture` exercises
  WebAssembly Interface Types (WIT) compatibility and host-linking behaviour.
- `pytest tests/e2e/ -v` runs the browser E2E suite locally.
- `pytest tests/e2e/scenarios/test_chat.py -v` or another single scenario path
  narrows browser debugging to one flow.
- `HEADED=1 pytest tests/e2e/scenarios/test_connection.py -v` runs a browser
  test visibly for UI debugging.

### 3.4 Database-backed local work

The default local path is self-contained, but some work benefits from a local
PostgreSQL instance with `pgvector`.

- Application PostgreSQL configuration uses `DATABASE_URL`. The developer guide
  documents the expected local setup for `createdb` and
  `CREATE EXTENSION IF NOT EXISTS vector;` for running the application itself.
- Test execution does not use that database. On Linux, the `embedded-postgres`
  feature runs the PostgreSQL-backed tests against an embedded cluster each
  test process owns; no local PostgreSQL is needed.
- Setting `TEST_DATABASE_URL` runs the test fixture against an external
  database instead, and takes precedence over the embedded cluster.
- Coverage jobs and the all-features validation paths enable the embedded
  cluster; none of them starts a database service.

## 4. Continuous integration strategy

### 4.1 Code-style gates

`.github/workflows/code_style.yml` handles formatting and lint enforcement.

- Linux formatting checks run `cargo fmt --all -- --check`.
- Linux Clippy runs across default, libSQL-only, and all-features
  configurations with `-D warnings`.
- Windows Clippy mirrors that matrix for main-bound PRs.
- A roll-up `code-style` job turns the matrix into one branch-protection
  signal.

### 4.2 Core test matrix

`.github/workflows/test.yml` is the main automated test workflow.

- Linux host tests run via `cargo nextest run --workspace`. Pull requests run
  the default configuration only, with the embedded PostgreSQL cluster; other
  events add the libSQL-only configuration. There is no all-features leg in
  this workflow; `coverage.yml` runs it.
- The workflow builds the GitHub WASM tool before tests that depend on its
  metadata and schema.
- The workflow also rebuilds WASM channels for integration coverage.
- Separate jobs cover Telegram channel tests, Windows compilation, WIT
  compatibility, Docker image buildability, and extension version-bump checks.
- A `run-tests` roll-up job is used as the branch-protection target.

### 4.3 Coverage jobs

`.github/workflows/coverage.yml` runs on pushes to `main`.

- Rust coverage uses `cargo-llvm-cov` across all-features, default, and
  libSQL-only configurations.
- PostgreSQL-backed coverage legs run their database tests against the
  embedded cluster each test process owns (`pg-embed-setup-unpriv`, the
  `embedded-postgres` feature); no database service is started and no migration
  step runs, because the fixture migrates its own template.
- E2E coverage builds an instrumented libSQL-only binary, runs the browser
  suite, and uploads a separate `e2e` coverage report.
- Coverage is uploaded to Codecov with separate flags for the feature-matrix
  coverage and the E2E coverage lane.

### 4.4 Browser E2E workflow

`.github/workflows/e2e.yml` covers the web gateway and user-facing browser
flows.

- It can be triggered by `workflow_call`, by a path-filtered pull request on
  `src/channels/web/**` or `tests/e2e/**`, and by manual dispatch. The daily
  scheduled run in `mutation-testing.yml` calls it.
- It compiles the binary once, uploads it as an artefact, and then fans test
  slices out in parallel.
- The scenario groups are currently `core`, `features`, and `extensions`.
- Failure screenshots are uploaded as artefacts for debugging.

### 4.5 Regression enforcement

`.github/workflows/regression-test-check.yml` is not a test runner, but it is
part of the testing strategy because it enforces the expectation that fix PRs
carry test changes.

- It activates for pull requests.
- It detects fix-style PRs from the title or commit subjects.
- It allows explicit opt-out through the `skip-regression-check` label or the
  `[skip-regression-check]` commit-message marker.
- It exempts docs-only and static-only changes.
- It fails the PR if a fix appears to land without any accompanying test
  changes.

## 5. Periodic suites

At the time of writing, the repository has one explicit scheduled test suite in
CI:

- `.github/workflows/mutation-testing.yml` runs daily at 10:50 UTC and calls
  `e2e.yml` and `test.yml`.

This periodic run is useful because it exercises the browser-facing runtime
outside the narrow set of pull requests that touch web code or E2E fixtures.

When a scheduled run of the audit, formal verification, mutation testing or
Rust boundaries workflow fails, its `report-failure` job opens an issue, or
comments on the open one.

Coverage runs on pushes to `main`, but it is not currently scheduled as a
time-based periodic workflow.

## 6. Ad hoc and specialized validation

The repository also provides focused validation tools that are useful outside
the main PR gates.

### 6.1 Coverage helper

`scripts/coverage.sh` provides a local coverage path based on `cargo-llvm-cov`.

- By default, it runs library tests only for speed.
- It can filter to specific tests or modules.
- It supports HTML, text, JSON, and LCOV output.
- `COV_ALL_TARGETS=1` expands from the fast library-only path to include
  integration targets.

### 6.2 Boundary and policy checks

`scripts/check-boundaries.sh` is an ad hoc repository-consistency validator.
Among other checks, it verifies:

- external-service integration tests are feature-gated correctly;
- silent test-skip patterns are not used;
- other architectural boundaries are not being violated while test code grows.

### 6.3 Focused browser diagnostics

The E2E suite itself is a useful ad hoc debugging surface.

- Individual scenarios can be run directly with `pytest`.
- `HEADED=1` allows visible browser debugging.
- failure screenshots are preserved in CI;
- `tests/e2e/README.md` and `tests/e2e/CLAUDE.md` document fixtures, mock
  services, and debugging flow in detail.

### 6.4 Manual health and smoke checks

The repository also exposes validation paths that are not full test suites but
are still valuable during investigation.

- `axinite doctor` runs active health diagnostics against the local
  environment and configuration.
- Docker image build jobs in CI provide a packaging-level smoke test.
- WIT compatibility tests and standalone channel builds provide focused
  extension-surface validation when WASM contracts change.

## 7. Practical test-selection guidance

The intended workflow is layered.

Table 3. Suggested validation depth by change type.

<!-- markdownlint-disable MD013 -->
| Change type                                    | Recommended local path                                                                                            |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| Small Rust logic change with no feature impact | `make check-fmt`, `make lint`, targeted Rust test, then `make test` if broader impact exists                      |
| Backend or feature-flag change                 | `make all` or at minimum `make typecheck`, `make lint`, and `make test-matrix`                                    |
| WIT, WASM tool, or channel work                | relevant local Rust tests plus `make build-github-tool-wasm`, channel build scripts, and WIT compatibility checks |
| Web gateway work                               | relevant Rust tests plus `pytest tests/e2e/` or a narrowed E2E scenario set                                       |
| Bug fix                                        | matching regression test plus the normal validation path for the touched subsystem                                |
| Coverage investigation                         | `scripts/coverage.sh` or the CI coverage workflow model                                                           |
<!-- markdownlint-enable MD013 -->

The important pattern is not "run everything, every time". The strategy is to
keep the default path fast enough for normal work, keep higher-confidence paths
available for risky changes, and preserve deterministic suites, so failures are
actionable rather than noisy.
