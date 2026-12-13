# Typed setup fields and delegated endpoint binding persistence (2.1.1)

Status: COMPLETE — final gate evidence at `52d79678` (2026-12-01); roadmap
2.1.1 checked, subject to reopening if a later in-scope finding appears.

This execution plan (ExecPlan) is a living document. Keep its progress,
decisions, verification evidence, and conformance links current at every
milestone. This branch delivers the implementation in milestones M1-M5: typed
declarations and the planner, dual-backend encrypted bindings, the manager
service and web contract, both interfaces, and the tested model bridge.

## Purpose and observable outcome

A user can configure a confidential endpoint in extension setup alongside an
API credential. The credential remains in `SecretsStore`; the endpoint goes
through a dedicated validation service into an encrypted, user- and
extension-scoped binding store. Reloading setup shows configuration status,
never the saved URL. Replace and clear actions work without revealing it.
PostgreSQL and libSQL provide the same behaviour across process restarts.

This implements roadmap **2.1.1**, the first phase of RFC 0004. It does not
implement delegated network execution, WIT calls, credential injection by
endpoint identity, request approvals, or a JMAP pilot. Those belong to
2.1.2–2.1.4. Here, configured means setup validation succeeded; it neither
grants transport authority nor proves that a remote service is reachable.

## Conformance basis

The original inspection baseline was commit
`9290dbc191d928cab6182904582491fc35dfb33e`. On 2026-11-12 this branch was
rebased onto `origin/main` at `7e1c20528e2b76dd6b7acc126ac4c0de7276680b`,
including [PR #492](https://github.com/leynos/axinite/pull/492), merged as
`725715f81190b64cbef0de5092bd5e07c95cd09e`. Its
[completed tooling plan](import-prover-tools.md) and the current Makefile,
`scripts/prover_cli.py`, and `.github/workflows/formal-verification.yml` are
the shared proof-tooling baseline. Runtime reconnaissance below describes the
original inspection; recheck affected symbols before implementation. Governing
sources are:

- [Roadmap 2.1](../roadmap.md#21-delegated-endpoint-requests).
- [RFC 0004](../rfcs/rfc-0004-tokenized-delegated-authorized-endpoint-requests.md).
- [Architecture overview](../axinite-architecture-overview.md).
- [Accepted ADR 0017](../adrs/adr-0017-confidential-endpoint-setup.md).

RFC 0004 remains Proposed; approval of this plan accepts only the scoped
choices below, not all later RFC phases. There is no separate
terms-of-reference document.

The selective trace identifiers are:

- **R1:** RFC typed fields and roadmap success: declared values go to their
  correct store; existing packaged secret-only setup remains usable.
- **R2:** RFC binding store: scope, encryption, validation before persistence,
  replacement, clearing, and both backend implementations.
- **R3:** RFC setup UI: status-only reads and useful, confidential failures.
- **R4:** Phase objective: preserve capability, authentication, and approval
  boundaries; no new guest or model endpoint-discovery surface.
- **R5:** Delivery: substantive proof for the selected pure kernel, executable
  integration tests, documentation, and honest roadmap completion.

R1 maps to M1/M3 and A1/A3; R2 to M2 and A2; R3 to M3/M4 and A3/A4; R4 to every
milestone and A2/A4; R5 to M1/M5 and A1/A5. Acceptance identifiers are defined
below. Roadmap 1.2 is the prerequisite; confirm its completed contract tests
remain passing before final delivery.

## Repository orientation and required reading

Begin with `AGENTS.md` and these orientation documents:

- [Contents](../contents.md).
- [Product direction](../welcome-to-axinite.md).
- [Repository layout](../repository-layout.md).
- [Architecture overview](../axinite-architecture-overview.md).

Read `src/tools/README.md`, `src/channels/web/CLAUDE.md`, `src/db/CLAUDE.md`,
`src/setup/README.md`, and `tests/e2e/CLAUDE.md` before modifying their
surfaces. The main seams at the inspected baseline are:

- `src/tools/wasm/capabilities_schema/auth.rs`: `ToolSetupSchema` currently
  exposes `required_secrets`. Its parsing tests are under
  `src/tools/wasm/capabilities_schema/tests/`.
- `src/channels/wasm/schema/setup.rs`: channel `SetupSchema`, including
  legacy secret auto-generation. Channels remain secret-only in scope, but must
  keep working through the shared setup API.
- `src/extensions/manager/setup_secrets.rs`: `get_setup_schema` and
  `save_setup_secrets` load manifests, write credentials, and activate tools.
  `src/extensions/manager/channel_state.rs` owns `check_tool_auth_status` and
  `setup_secrets_state`; token and setup readiness are currently coupled.
- `src/channels/web/types/extensions.rs` and
  `src/channels/web/handlers/extensions/setup.rs`: setup request/response types
  and handlers, including server-sent events (SSE).
- `web-src/axinite/src/lib/api/contracts.ts` and
  `web-src/axinite/src/components/extensions-preview.tsx`: the default Solid
  interface. `src/channels/web/static/app.js` is a supported legacy interface,
  selected by `AXINITE_WEB_UI=legacy`; both need the new contract.
- `src/db/traits/`, `src/db/forwarders.rs`, `src/db/postgres.rs`,
  `src/db/libsql/`, `src/history/`, `migrations/`,
  `src/db/libsql_migrations.rs`, and `migrations/libsql_schema.sql`: storage
  ports, adapters, and schema versions. Read current migration allocation
  before choosing the next version; do not edit an applied migration.
- `src/secrets/crypto.rs`: existing authenticated encryption primitive.
  Its current encrypt/decrypt API does not authenticate row identity.

Use the `codegraph-mcp`, `hexagonal-architecture`, and `rust-router` skills.
Route proof work through `rust-verification` and `verus`; use `firecrawl-mcp`
for primary-source tooling or protocol gaps. CodeGraph was unavailable in this
planning session; direct reads and `rg` were used as fallback. Agent teams
exchange excerpts through `context_pack`, but this document is the persistent
handoff and does not require those temporary packs.

The testing references are:

- [rstest fixtures](../rust-testing-with-rstest-fixtures.md).
- [Dependency injection](../reliable-testing-in-rust-via-dependency-injection.md).
- [Doctests](../rust-doctest-dry-guide.md).
- [Complexity and refactoring](../complexity-antipatterns-and-refactoring-strategies.md).
- [rstest-bdd](../rstest-bdd-users-guide.md).
- [Formal verification](../formal-verification-methods-in-axinite.md).

Use fallible fixtures, injected clocks/randomness/stores, and no process-wide
environment mutation. Keep new modules below 400 lines and isolate policy from
orchestration rather than adding branches to the existing manager.

## Behavioural contracts before implementation

**C1 — typed declaration and routing.** A validated schema has unique field
keys. A secret field key is its credential name; an endpoint field key is
exactly its opaque `endpoint_name`, with a separate `endpoint_kind`. Normalized
destination identities must be unique, including legacy secret declarations;
two fields cannot alias the same stored value. Multiple named endpoints per
extension are supported. The authenticated host context supplies user and
installed extension identity; neither comes from submitted values. Reject
undeclared keys, duplicate keys (including duplicate JSON object members),
unknown tags, wrong-kind values, and malformed declarations before any write.
Never infer kind from a string that happens to resemble a URL.

Preserve deserialization of shipped `setup.required_secrets` manifests by
normalizing them at the manifest boundary into secret fields. If both legacy
and new non-empty field declarations are supplied, reject the manifest rather
than silently merging conflicting definitions. This compatibility serves
existing installed artefacts. Update application-internal callers and both
bundled UIs together; do not add deprecated source API wrappers or a second
secret-only runtime implementation.

**C2 — validation and storage.** Endpoint input must parse as an absolute HTTPS
URL with a host and no userinfo, fragment, or query. Query credentials belong
in credential configuration, not endpoint setup. Reject control characters,
backslashes, local-only hostnames, and non-public IP literals, including
alternate numeric spellings after parsing. Preserve the parsed path semantics
and use one canonical serialization; do not hand-write a second URL parser.
Canonicalization must be idempotent for accepted inputs.

Setup validation is offline: do not fetch, resolve DNS, follow redirects, or
contact the supplied endpoint. Domain-name syntax checks cannot rule out
private DNS answers or rebinding; later transport must resolve and authorize
addresses at connection time. Endpoint kind is declarative metadata here;
`jmap` does not trigger discovery or provider HTTP checks. A record can be
configured without being reachable. Record a validation-policy version so
unknown or stale versions cannot silently count as valid after policy changes.

The store key is `(user_id, extension_name, endpoint_name)`. Values contain
versioned authenticated ciphertext, salt/nonce as required by the existing
crypto primitive, endpoint kind, validation-policy version, and timestamps. Do
not persist a plaintext origin, URL, path, or free-form error. Authenticate the
entire scope, endpoint kind, validation-policy version, and envelope version
using unambiguous length-delimited associated data and endpoint-specific domain
separation. Keep existing secret ciphertext readable. Decryption, unknown
envelope versions, and corrupted records fail closed with a safe error category.

**C3 — mutation and failure semantics.** Omitted fields mean keep; endpoint
`set` means validate then replace; endpoint `clear` means remove and is
idempotent. Empty endpoint strings are invalid, not implicit clear. Retain
legacy empty-secret keep behaviour in the manifest-normalized secret path. A
missing required endpoint is `needs_input`; backend/decryption failure is
`error`, not an absent record. Optional absent fields do not block readiness.
Any declared field with a read/authentication error blocks aggregate readiness,
including an optional field. An authenticated record with a stale policy
version or a kind different from its current declaration is invalid and needs
attention; replace or clear it explicitly. Do not silently revalidate.
Undeclared rows are retained for rollback but never surfaced; reintroduced
names require kind/policy checks. Successful extension removal deletes that
scope through the service; removal failure is reported and retried explicitly,
not silently ignored.

Validate the complete submission before effects. A validation failure leaves
both stores unchanged. Persistence across the credential store and endpoint
store is not a distributed transaction: after validation, apply operations in a
deterministic order and return safe per-field outcomes on an I/O failure.
Distinguish `committed`, `unchanged`, `indeterminate`, and `unattempted`
per-field outcomes. A lost acknowledgement after a possible commit is
indeterminate; never claim unchanged without confirmation. Previously committed
fields may remain; unattempted fields are identified, no success/activation
event is emitted, and the UI refreshes authoritative status. Never attempt
unsafe compensating writes that might overwrite a concurrent save. Retrying a
set has the same logical result only without intervening writes; timestamps and
random ciphertext may change. Retrying after uncertainty is an explicit user
action which may overwrite another administrator. Do not replay mutations
automatically. Status refresh confirms availability, not which concurrent
replacement won. Each endpoint replace/clear is atomic, with last database
commit winning; do not promise compare-and-swap semantics.

**C4 — confidentiality and readiness.** GET, submit responses, errors, SSE,
tracing, audit metadata, tool catalogues, and model-visible output carry only
declared identifiers and status. Do not derive `Debug` or `Serialize` that
exposes submitted URLs or decrypted values. Do not log raw request bodies,
parser errors, ciphertext, or backend error chains on this path. Unknown
submitted keys must not be reflected because they may themselves contain a URL.
UI input is cleared after submission and never stored in browser storage. The
user necessarily sees their own entered value; the server never returns it.

Readiness requires no declared-field error/invalid state, all effective
required setup fields available, and the existing authentication requirements.
Effective credential availability preserves existing token-authoritative auth
and approved auto-resolved intermediate OAuth fields; do not newly require
intermediate client credentials when the existing auth contract does not.
Endpoint requirements are always checked, including tools with an auth section.
A valid OAuth token cannot bypass a missing required endpoint. Conversely,
endpoint setup does not satisfy OAuth. An endpoint-only edit creates no new
grant-purge obligation and must not start reauthentication, but it may complete
a cleanup already pending from an earlier credential write. After clear,
recompute readiness before activation; future delegated use must always check
current bindings, never cached setup success. Existing raw-URL HTTP grants, WIT
contracts, and approvals remain untouched.

## Abstract model and proof sketch

Define the model before executable structures. Let `D` be a finite sequence of
declarations with unique keys and kind `Secret` or `Endpoint`. Let `V` be a
finite sequence of submitted operations, preserving duplicates until they are
rejected. Let `S` map scoped endpoint keys to validated confidential values;
credential availability is a separate abstract input. Payloads are opaque
atoms: no proof reasons about cryptography or URL syntax.

`plan(D, V, scope)` returns either a rejection or two disjoint sequences of
credential and endpoint operations. Its specification is relational: each
accepted submitted operation has exactly one matching declaration and one
output in the matching destination, with the host scope unchanged. Rejection
produces no executable operations. `apply(S, op)` replaces or removes only that
operation's exact scoped key. `summary(D, availability, auth)` exposes only
identifiers, categories, and readiness, never payload atoms.

Preconditions for accepted operations are a valid declaration set, unique
submitted keys, matching variants, and successful endpoint validation evidence.
Malformed inputs are part of the total rejection contract, not excluded from
all reasoning by a precondition. Postconditions include preservation of other
keys and exact readiness over all required declarations. The representation
relation maps Rust validated identifiers to model keys, vectors to sequences,
DB rows to scoped entries, and encrypted/decrypted values to the same opaque
atom only after authentication succeeds. A missing row and a store failure must
remain distinct in this relation. Declaration-to-storage mapping is injective;
endpoint field keys equal endpoint names and secret keys equal credential
names. The model includes missing, valid, stale, and error states, rather than
collapsing availability to a boolean.

The initial semantic proof hypotheses are:

- **P1 partition and conservation:** for arbitrary-length accepted inputs,
  every operation occurs exactly once in the correct output and no invented
  operation occurs; permutations of unique input operations have equivalent
  effects. Wrong variants or unknown/duplicate keys reject the whole plan.
- **P2 scope preservation:** a finite sequence of accepted operations changes
  only the designated scoped keys; identical endpoint names under other users
  or extensions remain unchanged. Clear is idempotent; replacement preserves
  every non-target value.
- **P3 projection and readiness:** equal declarations, availability, and auth
  state (including field error/invalid states) yield equal public summaries
  when only confidential payloads differ; readiness holds exactly when no
  declared field is invalid or errored, every effective required field is
  available, and existing auth requirements hold. This proves payload
  independence of the projection, not timing non-interference or arbitrary
  system-wide information-flow safety.

These are proposed semantic lemmas, not a prescribed solver decomposition.
Refine them if real verification conditions demand it. Do not introduce
`assume`, `admit`, external/trusted proof bodies, or an axiom equivalent to a
conclusion. Keep unproved statements here until the proof milestone is ready.
Do not prove URL parsers, AES, SQL, or Tokio from first principles.

Select Verus for P1–P3 because they apply to arbitrary sequence lengths and
scope identities in a small pure kernel. Prefer a shared executable kernel used
by production and the proof harness. If Verus cannot compile the exact
production representation, use the repository's documented separate proof model
with an explicit refinement relation, exhaustive finite tag truth tables,
source-drift checks, and generated differential tests. Record exact production
functions corresponding to P1–P3 in `verus/README.md`; every change to mapped
functions must update/review the representation mapping and differential
properties. Bridge CI must fail when mapped sources change without the bridge
record being updated. A refreshed hash alone is not refinement evidence. Label
this as a model proof with a tested bridge, not formal verification of all
production Rust. Escalate if the bridge cannot be made reviewable; do not
silently downgrade the promised guarantee. No proof infrastructure is
implemented in this PR.

## Intended design and interfaces

Create a cohesive `src/extensions/setup/` feature module, with `model.rs`,
`policy.rs`, `service.rs`, and small tests as needed. Keep domain policy pure:
no Axum, SQL, `reqwest`, filesystem, or encryption imports in `policy.rs`. The
feature owns `SetupField`, `SetupOperation`, `SetupState`, `BindingKey`,
`EndpointName`, and semantic errors. Exact filenames may adapt within this
ownership boundary; update the plan as they do.

The driving service accepts host scope and typed operations and returns a safe
setup outcome. Its driven `EndpointBindingRepository` port reads ciphertext
records, atomically replaces/deletes one scoped record, and reads scoped
encrypted records in a bounded batch. Computing configured status authenticates
each current declared record and checks its kind/policy against the
declaration; metadata existence alone is never enough. Bound batch work by the
manifest limit and do not cache decrypted URL values between requests.
`EndpointBindingService` owns validation, crypto use, and status; repository
adapters perform persistence, not policy. Keep plaintext resolution private to
the service until the host execution consumer in 2.1.2 exists. Do not add a
guest-accessible getter.

Use a narrow store interface consistent with ADR 0006's native/dyn pattern and
the existing database factory; avoid widening every `Database` consumer if a
separately injected adapter suffices. Define the port in the feature, implement
PostgreSQL and libSQL adapters under `src/db/`, and construct them in an
owning-module factory. `ExtensionManager` orchestrates credential and endpoint
services; web handlers only decode input and project safe results. Backend
feature branching belongs in the factory, not `app.rs`.

Typed request values use explicit tagged variants, for example secret value,
endpoint set, and endpoint clear. Declarations and values are distinct types.
Response fields include safe labels, kind, optionality, and provided/configured
status. Errors use a semantic category plus a declared field identity where
available; no arbitrary source text. Keep existing auth setup URLs separate:
they must never be populated from a confidential endpoint value.

In the UI, render secret controls as passwords and endpoint controls as URL
inputs. Show the RFC's host-only explanation, Configured/Needs attention, and
explicit replace/clear actions. Keep blank edits from clearing values. Update
both Solid and legacy UIs, their API mocks, generated embedded assets, and
error handling together. The limited compatibility decision concerns packaged
manifests, not obsolete copies of application-internal DTOs.

## Milestones

### M1 — freeze contracts and establish the verified policy core

After approval, add failing `rstest` cases for C1/C3, then implement schema
normalization and a pure operation planner with all callers coherent. Add
property tests before proof engineering; they pressure-test the specification.
Create `verus/endpoint_setup.rs` with the model and substantive proofs P1–P3.
Reuse the shared tooling from PR #492 rather than importing it again. The
Makefile pins `rust-prover-tools` to `592558f7183b554fc749696246984c5d7300d029`;
`tools/verus/VERSION` and `tools/verus/SHA256SUMS` pin Verus
`0.2026.10.04.426d8b0`, and `tools/kani/VERSION` pins Kani `0.67.0`. Z3
`4.16.0` is installed through the same runner. Do not introduce a second runner,
`tools/rust-prover-tools/REF`, or replacement install targets.

Extend the existing `verus-proofs` job in
`.github/workflows/formal-verification.yml` to run the endpoint proof
explicitly as well as the existing tooling smoke proof. Preserve its read-only
permissions, pinned actions, and bounded execution. `make verus` without an
explicit proof selection currently verifies `verus/tooling_smoke/main.rs`; that
success cannot discharge P1–P3. Run
`make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs` for endpoint acceptance.
Keep the existing Kani smoke lane and `make formal-pr` tooling checks; this
plan introduces no endpoint Kani harness. No successful skip or placeholder
proof target is acceptable as milestone evidence.

Acceptance A1: invalid inputs produce no operations, both kinds route
correctly, required/optional/auth cases have witnesses, and Verus reports zero
verification errors with the intended theorem count recorded. Deliberately
misroute an endpoint or omit a scope component in a disposable patch and show
proof/test rejection, then restore and verify. Check exact production-to-model
mapping and no trusted shortcuts. Run all ordinary gates and
`make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`. Commit a coherent
domain-only plateau with no new setup behaviour advertised. If extraction needs
an unrelated architecture rewrite, stop for a deviation.

### M2 — validate, encrypt, and persist through both adapters

Add failing shared store-contract tests, crypto tamper tests, and URL
validation cases. Implement the service, scoped adapters, and additive
migrations. Use unique composite keys in both databases and atomic
upsert/delete operations; select the next available PostgreSQL and libSQL
migration versions. Exercise upgrade from the previous schema, repeated
migration, reopen, and fresh creation. Do not put URLs in generic settings or
credential rows.

Acceptance A2: save/reload/replace/clear work on real PostgreSQL and
file-backed libSQL; a second user/extension cannot observe or mutate the first
binding; wrong keys, corrupted ciphertext, tampered validation-policy versions,
and transplanted rows fail safely, including on status GET. Rejected
replacement leaves the previous binding intact. Unknown validation versions are
not ready; upgrading a manifest kind requires replacement or clear. Test
removed/reintroduced declarations and explicit uninstall cleanup. Concurrent
replace/clear tests agree with a legal commit order. Inspect raw rows and
captured logs for sentinel hostname/path/query leakage. Run ordinary gates,
`make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`, and
`make test-matrix NEXTEST_PROFILE=ci`. Commit the internal service plateau; no
transport capability is added.

### M3 — integrate setup, web contracts, and both interfaces atomically

Start with failing manager and HTTP integration tests. Replace secret-only
setup coordination with the typed service. Validate every field before writes;
model partial I/O failure explicitly and recompute status from stores. Preserve
channel secret auto-generation, token setup/validation, and activation where
appropriate. Gate activation on both authentication and setup state. Endpoint
edits must not route through unconditional OAuth-token purge. Capture HTTP
extraction, manager, DB, and SSE failures to check safe output categories.

Acceptance A3: mixed submissions route correctly; malformed batches have no
effects; store failures report partial outcomes without claiming success; lost
write acknowledgements report indeterminate outcomes; required endpoint absence
blocks readiness even with OAuth; approved auto-resolved intermediate
credentials keep working; optional corrupt fields block readiness;
endpoint-only replacement preserves OAuth. Secret-only channel/tool regression
suites pass. Complete the UI work below in this same milestone before running
ordinary gates and `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`.
Commit the API, both clients, generated assets, and fixtures together; no
committed plateau may break either bundled client.

#### M3 interface work

Write failing frontend and browser tests for URL/password controls, no-echo
reload, replacement, explicit clear, and sanitized partial-failure recovery.
Update Solid contracts/components and legacy JavaScript together, then build
embedded assets through the Makefile. Use a test-only synthetic manifest with
one secret and two endpoints; do not ship a non-working JMAP extension.

The M3 UI acceptance includes correct controls, replace/clear, and safe error
recovery in both interfaces. Run `make frontend-check`, `make frontend-test`,
`make frontend-build`, and `make frontend-verify` sequentially, then ordinary
gates and `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`. A build
failure does not justify hand-editing output.

### M4 — demonstrate end-to-end behaviour and recovery

Acceptance A4: an authenticated user submits mixed setup, reloads after a
server restart, sees Configured without the sentinel URL, replaces, clears, and
sees Needs attention. A second user cannot access the first binding. Inspect
responses, SSE, DOM, browser storage, server logs, and tool metadata for the
sentinel. No DNS/HTTP request to the configured endpoint occurs. Exercise
default and `AXINITE_WEB_UI=legacy` separately with child-process
configuration. Use `agent-browser` after loading its skill and running
`agent-browser skills get core`; use `css-view` for computed-style inspection
when checking the changed controls. Automated browser tests remain required.

Add `tests/e2e/scenarios/test_endpoint_setup.py` using real setup handlers and
persistent storage, not intercepted mock responses. From `tests/e2e`, run
`pytest scenarios/test_endpoint_setup.py -v`, with both interface variants
parameterized by fixtures. Extend fixtures to restart the same host/database
and to launch independent authenticated host contexts for scope tests; do not
invent multi-user identity headers. Run ordinary gates and
`make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs`, then commit the
system-level proof of behaviour. Record exact commands and results.

### M5 — reconcile documentation and completion evidence

Update `docs/users-guide.md` for setup, no-echo replacement/clear, validation
limits, partial-save recovery, and credential separation. Update
`docs/developers-guide.md` for tagged DTOs, test fixtures, proof commands,
refinement maintenance, and re-use of the service by future endpoint kinds.
Update `docs/axinite-architecture-overview.md`, `src/tools/README.md`,
`src/db/CLAUDE.md`, `src/channels/web/CLAUDE.md`, and the accepted ADR with
actual ownership and proof-influenced invariants. Extend the formal methods
document with endpoint proof obligations and their production relationship;
preserve PR #492's shared runner and tooling-scope documentation. Check
`FEATURE_PARITY.md` and update any affected status/notes in this branch; never
imply delegated requests already work. Add a precise entry if needed.

Acceptance A5: run the final ordinary, proof, backend-matrix, frontend, and E2E
gates on the final implementation candidate. Check conformance R1–R5 and record
evidence links, remaining limitations, and deviations. Only when all feature
acceptance conditions hold mark roadmap **2.1.1 done** using its checked-box
convention. Leave 2.1.2–2.1.4 unchanged. Commit gated documentation and final
evidence; do not mark completion for a plan or for partial tests.

## Verification plan

A1/P1–P3 use Verus over the pure model/kernel plus `proptest` refinement
checks. Generate declarations and histories by construction, not rejection
filters; record coverage for empty input, mixed kinds, duplicates, missing
required values, optional values, every operation, and distinct scopes. Use
non-empty accepted witnesses as well as rejection witnesses. Differential
checks compare independently specified effects, not a second copy of the
production loop. Saved failing seeds become named regressions. Kani adds no
needed evidence here and is not planned for async or crypto code.

A2/C2 use parameterized `rstest` validation tables and `proptest` accepted-URL
canonicalization idempotence. Include HTTPS hosts, ports, internationalized
names, IPv4/IPv6, numeric IPv4 aliases, empty/oversized inputs, credentials,
fragments, queries, control characters, and malformed authorities. Bound
requests by the existing gateway body limit and add explicit schema/value
length and field-count limits documented with tests at limit and limit plus
one. Initial limits: 128 fields/operations, 128 UTF-8 bytes per key, 64 bytes
per endpoint kind, and 8192 bytes per endpoint URL. Enforce these before
expensive parsing/encryption and retain stricter existing gateway limits. Test
parsed IP classification rather than text prefix matching.

A2/C3 also use shared backend contract tests and injected write/crypto
failures. Test persistence after restart, isolation, upsert uniqueness,
idempotent clear, concurrent operations, and cancellation before/after commit.
Both databases must execute tests; an unavailable service is a blocker, not a
skip. Cryptographic randomness, authenticated-encryption correctness, SQL
atomicity, gateway identity, the URL parser, and Rust/Verus toolchain soundness
are external assumptions. Test the repository's calls to these interfaces; the
proofs do not establish those libraries' internals.

A3/A4 use `rstest-bdd` scenarios at `tests/features/endpoint_setup.feature`,
bound from a focused Rust test module. Use shared fallible `rstest` fixtures.
Use `googletest::assert_that!` for rich matchers and `pretty_assertions` for
structured comparisons; the former does not require a non-fatal assertion
runner. Existing dependencies already include `rstest`, `rstest-bdd`,
`pretty_assertions`, `insta`, and `proptest`; add a SemVer-compatible dev
dependency on `googletest` during implementation. Do not upgrade unrelated
dependencies.

The minimum behavioural specification is:

```gherkin
Feature: Confidential extension endpoint setup
  Scenario: Configure and reload mixed fields
    Given an installed tool declares a secret and a required endpoint
    When its user saves valid values and restarts the host
    Then the endpoint is configured and the credential remains separate
    And setup responses contain no endpoint URL

  Scenario: Reject a malformed replacement without effects
    Given a configured endpoint and credential
    When a mixed submission contains an insecure endpoint URL
    Then neither stored value changes
    And the error identifies a safe validation category

  Scenario: Clear a required endpoint
    Given a configured required endpoint and a valid OAuth token
    When its user explicitly clears the endpoint twice
    Then setup needs input and the OAuth token is unchanged

  Scenario: Preserve scope isolation
    Given two users have the same extension and endpoint name
    When the first user replaces their endpoint
    Then the second user's configuration is unchanged

  Scenario: Recover from a partial save
    Given a valid mixed submission and an injected second-store failure
    When the user saves the submission
    Then the response reports committed and unattempted fields safely
    And no successful activation event is emitted

  Scenario: Lose a write acknowledgement
    Given a valid endpoint replacement
    When the database commits but its acknowledgement is lost
    Then the outcome is indeterminate
    And recovery offers explicit replacement without claiming no write occurred
```

Add unhappy and edge scenarios for unknown tags, duplicate keys, missing
required fields, corrupt records, missing crypto configuration, and stale
validation versions. `insta` snapshots cover all typed GET/submit/error/SSE
variants using synthetic data, paired with explicit no-sentinel assertions.
Never accept snapshots containing a real endpoint or credential. Snapshots
check output consistency; they do not substitute for the confidentiality
contract. A seeded fault that serializes the URL must fail the leak assertions.

## Concrete commands and evidence discipline

Run from the repository root. For each milestone, first run the new focused
test and record its expected failure before implementing the change, then
record its passing result. Proposed focused invocations, once targets exist:

```bash
cargo nextest run --workspace -E 'test(endpoint_setup)'
cargo nextest run --workspace --no-default-features \
  --features libsql-test-helpers -E 'test(endpoint_setup)'
make install-verus
make install-z3
make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs
```

Introduce a focused feature-test alias if useful, but reuse the existing proof
Make targets and `scripts/prover_cli.py`. The wrapper sets
`CARGO_INCREMENTAL=0` and supplies `VERUS_Z3_PATH`; direct unpinned runner
commands are not the project proof gate. Installers require network access and
the pinned Z3 binary requires glibc 2.39 or newer. A loader or admission
failure is an infrastructure blocker, not a proof result. At each major
milestone run the repository aggregate sequentially, never with `-j`; current
`make all` runs `make check-fmt`, `make lint`, `make test`, and
`make spelling`. Run formatting before those gates. The gate runner uses
`set -o pipefail` and `tee`, preserving the command status. For example:

```bash
set -o pipefail
make all 2>&1 | tee /tmp/all-axinite-2-1-1.out
make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs 2>&1 | tee /tmp/verus-axinite-2-1-1.out
make test-matrix NEXTEST_PROFILE=ci 2>&1 | tee /tmp/matrix-axinite-2-1-1.out
make markdownlint 2>&1 | tee /tmp/markdownlint-axinite-2-1-1.out
make nixie 2>&1 | tee /tmp/nixie-axinite-2-1-1.out
git diff --check
```

Execute these as separate sequential commands and stop on failure; the block is
a command inventory, not permission to continue after a failed command. Run
`make audit` for manifest, lockfile, or proof supply-chain changes. Run Rustdoc
tests explicitly (`cargo test --doc` and the libSQL-only equivalent) when
adding API examples because nextest does not run doctests. The existing
`make test-prover-tools` target exercises real Kani/Verus tools and deliberate
negative controls. Run it and `make test-workflow-contracts` when extending
proof selection or CI, preserving checksum and non-zero exit contracts. A
successful proof run must report actual verified obligations, never zero
selected proofs.

Delegate full candidate gates to `scrutineer`; no other agent runs competing
full gates. Respect shared Cargo cache and compiler admission. Do not override
`RUSTC_WRAPPER`/`RUSTDOC`, place build targets in `/tmp`, kill another build,
or repair host services. Log capacity/admission failure separately from source
failure and report disk exhaustion immediately. Gate every commit and commit a
coherent logical change; failed red tests are evidence, not commits to ship.

The original planning delivery ran `make markdownlint`, `make nixie`, and
`git diff --check`, published the branch over verified SSH, refreshed its
tracking ref, and opened a draft PR with the plan and Lody links. Approval was
granted on 2026-11-18, so the implementation delivery runs the ordinary,
Markdown, proof, frontend, and E2E gates recorded in the Progress section
instead of the planning-only subset.

## Constraints

Preserve both databases, all existing secret-only packaged extensions, and both
supported web interfaces. Do not store endpoints as credentials or plaintext
settings. Do not expose stored endpoints through tool/model APIs. Do not widen
raw HTTP permissions or conflate setup validity with permission to connect.
Implementation began only after approval on 2026-11-18. No proof shortcuts,
lint suppressions, fake passing gates, or roadmap completion before the
acceptance conditions held.

## Tolerances (exception triggers)

Ordinary function splitting, test placement, and migration number allocation
are permitted within the approved ownership boundaries. Stop and record a
BLOCKED deviation if a change requires a new transport capability, breaking a
deployed manifest contract, cross-extension sharing, a global persistence
refactor, a new non-test runtime dependency beyond the agreed crypto reuse, or
weakening a stated contract. Likewise stop if formal model/production
refinement cannot substantiate the selected guarantee. Describe options and
upstream impacts before requesting approval; silence is not approval.

## Risks

The largest risks are accidental raw-value logging, OAuth-token deletion from
reusing the old save path, and overstating offline validation. Typed safe
results, an endpoint-only mutation branch, and explicit status semantics
address these. Multi-store partial failure is deliberately visible rather than
hidden behind an unrealisable transaction. Concurrent last-commit-wins updates
can overwrite another administrator's edit; document that limitation.

Encryption protects database contents, not a compromised host, user-entered
browser values, or memory dumps. Logical deletion does not securely erase old
WAL pages/backups. Preserve key availability for restore and rollback; key
rotation is not introduced here. Metadata identifiers remain visible, so they
must be manifest-defined opaque names, not copied hostnames.

Shared Verus/Kani tooling is now available, but endpoint proof representation
may still expose constraints. M1 settles the refinement boundary before storage
and UI work. The refreshed target pins `nightly-2026-10-16` in
`rust-toolchain.toml` and configures the development build standard in
`.cargo/config.toml`. Use `make check-build-tools` and the documented installer
when required; do not bypass the build standard. Borrow-checker posture remains
unverified: inspect wrapper flags and use the Rust router's canary before
borrow-sensitive API workarounds. The plan assumes no particular borrow checker.

## Idempotence and recovery

Before each milestone inspect Git state and retain unrelated edits. Additive
migrations must be safe to rerun; never drop tables as an automated rollback.
Back up persistent data and master-key material through existing operator
procedures before deployment. Application rollback leaves the new table unused;
preserve it for roll-forward and avoid reverting encryption formats without a
data migration. Retry interrupted tests against disposable fixtures, not real
user bindings. After uncertain save completion, reload status and retry
explicit operations; never imply that an error proves no commit occurred.

## Progress

- [x] 2026-11-17: Rebased onto the PR target again and reconciled the contents
  conflict, preserving both entries. Upstream PR #464 landed ADR 0015 for the
  audited unsafe boundaries, so the endpoint ADR moved to 0016.

- [x] 2026-11-12: Rebased onto the PR target and reconciled the contents
  conflict, preserving both plans and moving the endpoint ADR to 0015 under
  `docs/adrs/`. Updated M1 and proof gates to reuse merged PR #492 tooling.

- [x] 2026-10-20: Inspected baseline, RFC, roadmap, and module boundaries.
- [x] 2026-10-20: Renamed the branch and completed Wyvern reconnaissance.
- [x] 2026-10-20: Drafted contracts, proof sketch, milestones, and proposed ADR.
- [x] 2026-10-20: Six expert perspectives reviewed and revisions reconciled.
- [x] 2026-10-20: `make markdownlint` passed its spelling prerequisite;
  generated `typos.toml` has no tracked diff. Direct candidate lint is required
  because this target selects committed changes only.
- [x] 2026-10-20: Nixie and diff whitespace checks passed. Direct Markdown
  lint found three overlong reference lists; split them before final checks.
  Publication and final candidate gate evidence are recorded in the draft PR.
- [x] 2026-11-18: Explicit user approval obtained; implementation authorized.
- [x] 2026-11-18: M1 verified policy core implemented. Added
  `src/extensions/setup/` (`model.rs`, `error.rs`, `endpoint.rs`, `policy.rs`,
  `manifest.rs`, `tests.rs`, `endpoint_tests.rs`, `planning_tests.rs`) with
  typed declarations, offline endpoint validation, planner, and legacy manifest
  normalization. Extended `ToolSetupSchema` with typed `fields` and public
  re-exports. Added 52 passing `rstest`/`proptest` cases covering C1, C2, and
  C3. Added `verus/endpoint_setup.rs` (P1–P3, 28 verified, 0 errors) and
  `verus/README.md` refinement mapping; extended the `verus-proofs` job.
- [x] 2026-11-18: Split the policy core to satisfy Whitaker's 400-line module
  limit and its two-branch conditional limit: endpoint validation moved to
  `endpoint.rs`, and tests split by contract (C1, C2, C3). Re-ran the focused
  `cargo test` (52 passed), `cargo clippy -D warnings`, scoped
  `whitaker --all -p axinite`, `make check-fmt`, `make spelling`, and
  `make markdownlint`; all passed. Both Verus proofs pass with the renamed
  `lemma_seq_new_len`/`lemma_seq_new_index` lemmas.
- [x] 2026-11-18: M1 full gate set passed and the domain plateau was committed
  as `7dba1ec9`. Scrutineer ran `make check-fmt`, `make lint`, `make test`,
  `make spelling`, `make markdownlint`, and both Verus proofs sequentially:
  4602 passed, 12 skipped; Verus 4/0 (smoke) and 28/0 (endpoint). No transport
  capability was advertised.
- [x] 2026-11-18: M2 encrypted dual-backend persistence implemented. Added
  domain-separated AEAD (`src/secrets/crypto/scoped.rs`) with endpoint-binding
  HKDF info and associated data over scope, kind, envelope, and validation
  policy; the credential API and ciphertext format are unchanged. Added
  `binding.rs` (scoped records, dyn/native repository port), `service.rs`
  (validation, sealing, authenticated status), and `binding_contract.rs`
  (shared A2 contract). Added PostgreSQL `V19` and libSQL version 19 in both
  the consolidated schema and `INCREMENTAL_MIGRATIONS`, plus
  `src/db/endpoint_bindings/` adapters and the backend-selecting factory.
  Focused tests: 97 setup/crypto cases passed; 6 backend contract, migration,
  reopen, and schema cases passed against embedded PostgreSQL and file-backed
  libSQL.
- [x] M2 gate evidence: `make check-fmt`, `make spelling`, `make markdownlint`,
      `make lint`, and `make test` passed (4635 passed, 12 skipped);
      `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs` reported 28
      verified, 0 errors. Matrix attempt 4 completed lane 1 (4637 passed, 12
      skipped; compile contract 1664.9s) and lane 2 (4516 passed, 7 skipped;
      contract 1973.9s) inside the 2400-second bound, proving the earlier
      timeouts were admission contention. Lane 3 reached 4636 of 4637 with
      four fixtures failing on `ENOSPC`, and lane 4 did not run, when the host
      volume reached 100%; that is disk exhaustion, not a contract result.
      Scrutineer logs are under `/tmp/*-2-1-1-m2.out`; no gate modified a
      tracked file.
- [x] 2026-11-23: M2 gate set re-run against `8a610e60`. `make check-fmt`,
  `make lint` (four Clippy lanes, both Whitaker lanes, Interrogate 1802/1802),
  `make typecheck`, `make markdownlint` and `make nixie` all passed.
  `make test` passed: 4635 run, 4635 passed, 12 skipped. `make verus` reported
  4 verified, 0 errors, and
  `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs` reported 28 verified, 0
  errors. `NEXTEST_PROFILE=ci make test-matrix` ran lane 1 to 4636 of 4637:
  4635 passed and only `trybuild::db_surface_compile_contracts` hit its
  2400-second bound while the compile-admission pool held 200 or more queued
  compiler groups; the summary ended `1 timed out` and `make` returned Error
  100. That is the same scheduling outcome recorded above, not a fixture
  diagnostic, and lanes 2-4 therefore did not run. The matrix must be re-run on
  a less contended host, or exercised by hosted CI, before the M2 plateau is
  called complete; the bound is not to be raised in `.config/nextest.toml`.
  Hosted CI has since run the full matrix on every published head, including
  `Tests (default)`: 45 checks passed with 2 skipped on `d1aa62ae` and
  `dc4e536d`, so lanes 3 and 4 are exercised there rather than on this host.
  Logs:
  `/tmp/{check-fmt,lint,typecheck,markdownlint,nixie,test,verus,verus-smoke,matrix}-2-1-1-m2-g3.out`.
- [x] 2026-11-19: The host's `whitaker` launcher was replaced, switching
  `make lint-whitaker` from the suite pinned under `~/.local/share/dylint` to
  the installer-managed suite. The newer suite reported `bumpy-road-function`
  in four pre-existing functions outside this plan's scope. Extracted helpers in
  `src/settings/access.rs`, `src/setup/prompts/selection.rs`,
  `src/tools/builtin/json.rs`, and
  `tests/tools_and_config/wit_compat/harness.rs` with no behaviour change;
  focused tests passed (56 settings, 6 JSON) and
  `make check-fmt lint typecheck` passes, including all four Clippy lanes,
  Interrogate, and both Whitaker lanes.
- [x] M3 setup service, web contracts, and both interfaces.
- [x] 2026-11-23: M3 implementation completed in `9abba98b`. The manager now
      reads typed
  declarations through the existing capabilities loaders, plans every
  submission with `plan_setup` before any write, executes effects with
  per-field outcomes (`stored`, `kept`, `cleared`, `failed`, `indeterminate`,
  `skipped`), preserves channel auto-generation at the manifest's declared byte
  length, gates activation on recomputed readiness, and purges a tool's OAuth
  grant only when a credential actually changed. The web contract adds
  `endpoints`/`ready`/`blockers` to the schema response, tagged endpoint
  operations to the request, and per-field outcomes to the response; both the
  Solid client and the legacy `app.js` render URL controls, replacement hints,
  explicit clears, and attention states. Focused evidence so far: 174 extension
  tests, 5 HTTP setup-contract tests, 620 frontend tests, Fluent coverage
  496/496, `make frontend-check`, `make frontend-test`, and
  `make frontend-build` pass. The Biome 2.6.2 bump committed on `main` had left
  30 frontend files unformatted; `bunx biome format --write` repaired them
  mechanically. `uvx semgrep` needs `UV_PYTHON=3.12` on this host because the
  default freethreaded 3.15 cannot build `ruamel-yaml-clib`; that is an
  environment constraint, not a code failure.
- [x] 2026-11-24: M3 committed as `9abba98b`, with the mechanical Biome
  reformat split into `56e9ad5f` so the feature diff stays reviewable. Gates at
  the committed tree: `make check-fmt`, `make lint` (four Clippy lanes, both
  Whitaker lanes, Interrogate), `make typecheck`, `make markdownlint`,
  `make test` (4650 passed, 12 skipped), the endpoint proof (28 verified, 0
  errors), `make frontend-check`, `make frontend-test` (620 tests),
  `make frontend-build`, and `make frontend-verify`. Whitaker's 400-line policy
  forced two extractions: the setup DTOs moved to
  `src/channels/web/types/setup.rs` and media/credential phase helpers to
  `src/app/phase_support.rs`. `clippy::result_large_err` required returning the
  rejection category instead of a whole response from `build_operations`.
- [x] M4 E2E and recovery evidence.
- [x] 2026-11-24: M4 implementation completed in `3fdd2e61`.
      `tests/e2e/scenarios/test_endpoint_setup.py`
  runs nine scenarios against real handlers and real libSQL storage: mixed
  submission persisted across a restart, idempotent clear, a rejected endpoint
  writing nothing, deployment isolation, an SSE frame that never carries the
  URL, and the UI state and replacement flows for both `solid` and `legacy`.
  The conftest gained a restartable handle with its own database file, its own
  `HOME` (the single-instance PID lock lives under `~/.axinite`), and a
  deterministic `SECRETS_MASTER_KEY`, since binding storage is unavailable
  without one. All nine pass:
  `.venv/bin/python -m pytest scenarios/test_endpoint_setup.py -v` →
  `9 passed`. The scope test asserts deployment isolation, because the gateway
  is single-user and hardcodes the extension-manager user id; per-user row
  isolation stays covered by the M2 repository contract. Remaining: the
  agent-browser/`css-view` computed-style pass, a full `scenarios/` regression
  run, and re-running the ordinary gates before the M4 commit.
- [x] 2026-11-24: M4 committed as `3fdd2e61`, with the clippy fix and the E2E
  virtualenv relocation in `973d0d13`. The E2E suite is nine scenarios for the
  endpoint flow; the whole `scenarios/` directory passes (44 passed, 1
  skipped). agent-browser confirmed the url/password controls, the no-echo
  reload, a replace, and a clear against a real server; `css-view` confirmed
  the computed styles of the setup controls. That pass found the new Solid
  classes had no CSS, which the same commit fixed. A local `.venv` under
  `tests/` had dropped Interrogate to 44% because it walks the tree regardless
  of `.gitignore`; moving it out of the worktree restored 1828/1828.
- [x] 2026-11-25: M5 committed as `0f80b507`. Updated `docs/users-guide.md`,
  `docs/developers-guide.md` (new §42), `docs/axinite-architecture-overview.md`,
  `src/tools/README.md`, `src/db/CLAUDE.md`, `src/channels/web/CLAUDE.md`, ADR
  0016 (now accepted, with its implementation record),
  `docs/formal-verification-methods-in-axinite.md`, and `FEATURE_PARITY.md`.
  Roadmap 2.1.1 was checked in `74de0396` and then withdrawn in `3c3c02bd` when
  the hosted ExecPlan assessment required further proof-bridge and evidence
  work; that work is committed, so the check was restored at the final review
  head and 2.1.2-2.1.4 are untouched. The endpoint proof reports 28 verified
  and 0 errors at the committed tree. The final full gate set (including the ci
  matrix and both frontend chains) is delegated to the scrutineer; the plan is
  complete only when that run is green.
- [x] 2026-11-25: Final gate set on 7446b01a (0f80b507 plus a docs-only plan
  commit). Passed: `make check-fmt`, `make lint` (four Clippy lanes, both
  Whitaker lanes, Interrogate 1828/1828), `make typecheck`, `make markdownlint`
  (including the spelling prerequisite), `make nixie`, `make test` (4650 run,
  4650 passed, 12 skipped in 3395 s), `make verus` (4 verified, 0 errors),
  `make verus VERUS_PROOF_FILE=verus/endpoint_setup.rs` (28 verified, 0 errors),
  `make frontend-check`, `make frontend-test`, `make frontend-verify`, and the
  full `verify:full` chain. `make test-matrix` lane 1 again reached 4650 of
  4652 with only `trybuild::db_surface_compile_contracts` terminating at its
  2400-second bound; the log shows over 2 500 `[build-limits]` admission lines
  and no fixture diagnostic, which is the scheduling outcome recorded above
  rather than a contract failure. Lanes 2-4 did not run for that reason. Logs:
  `/tmp/{check-fmt,lint,typecheck,markdownlint,nixie,test,verus,verus-endpoint_setup,test-matrix,frontend-check,frontend-test,frontend-verify,frontend-full}-2-1-1-m5.out`.
  The matrix remains the one gate without a local green verdict; hosted CI or
  a less contended host must produce it, and the repository bound is unchanged.
- [x] 2026-11-29: Hosted CodeScene rejected `0ce21625` for two functions in
  `src/extensions/setup/bridge_differential_tests.rs`: a Complex Method in
  `reference_plan` and Deep, Nested Complexity in
  `the_production_planner_agrees_with_the_reference` (file 9.10). The local
  `cs delta origin/main` had not surfaced either, so the hosted rule set is
  stricter. Decomposed both without changing behaviour: operation keys,
  declaration lookup, field-kind matching, and per-operation effect
  classification are now separate helpers, and the differential precomputes its
  declaration sets and operation sequences so it nests two loops instead of
  four. `cs check` on the file reports 10.00 and the six bridge tests pass.
- [x] 2026-11-29: Both follow-up assessments returned against `0ce21625` and
  named genuine plan gaps. Repaired them as follows.
  - **Readiness and activation (C3/C4).** `ExtensionManager::activate` now
    refuses while the setup snapshot is not ready, naming blockers by
    declaration. The public setup `ready` (GET and submit, including
    rejections) is now `ExtensionManager::setup_readiness`, which checks
    endpoints always, treats an auth section as token-authoritative, and
    includes the auth requirement. An endpoint-only setup edit no longer calls
    `auth()`, so it cannot start reauthentication; only a credential change
    purges the grant and restarts the flow. `channel_readiness.rs` lost its
    duplicate declaration logic: tool and channel listing states now come from
    `SetupSnapshot`, so an unreadable optional secret blocks readiness instead
    of being skipped.
  - **Removal retry (C3).** Endpoint-binding cleanup now runs before file
    deletion in both removal paths, so a cleanup failure leaves the extension
    identifiable and a retry succeeds. Regression test
    `a_failed_binding_cleanup_leaves_removal_retryable` uses a cleanup that
    fails once.
  - **Endpoint classification (C2).** Reject `2001:2::/48` and
    `100:0:0:1::/64`, plus ORCHID `2001:10::/28` / `2001:20::/28`,
    documentation `3fff::/20`, and SRv6 `5f00::/16`, with regression cases.
  - **Clients (C4/M3).** Solid renders credentials as `type="password"` bound
    to `setupValues`, so a successful save clears the DOM input; the outcome
    message is cleared only when a different extension is opened, not by the
    post-save status refetch. The legacy transport-error path now reloads the
    authoritative status and reports the outcome as unknown. A new frontend
    test covers masking, clearing, and message persistence.
  - **Bridge (A1).** The truth table is now the whole finite tag product
    (`bridge_truth_table.rs`, 5 relations × 2 optionalities × 6 operation tags
    = 60 cells) compared with a C1/C3 decision table. The differential compares
    full effect identities (kind plus destination), includes the empty
    submission, and its alphabet reaches wrong-kind, undeclared, blank, and
    insecure inputs; the reference now looks declarations up by name so
    `wrong_field_kind` is reachable, and validates structure over the whole
    batch before values. The drift record maps `service.rs`, `setup_schema.rs`,
    and `channel_readiness.rs`, and P3 is mapped to `setup_readiness` plus
    `auth_section_state`, not to the auth-less snapshot.
  - **Disposable production mutations (A1).** Misrouting endpoint-set to a
    secret effect in `policy.rs` made
    `every_tag_combination_matches_the_production_planner`,
    `the_production_planner_agrees_with_the_reference`, and the drift check
    fail; restoring the file returned all six bridge tests to green. Removing
    the user component from `encode_associated_data` in `service.rs` made
    `a_transplanted_record_is_corrupt` fail; restoring returned all 89 setup
    tests to green. The tree contains no mutation.
  - **Response coverage (verification plan).** `setup_snapshots.rs` adds
    `insta` snapshots for GET ready/blocked, submit success/partial/rejected,
    request `Debug` redaction, and the auth-completed and extension-status SSE
    variants, each paired with explicit sentinel assertions.
  - **Behaviour coverage (A3).** The feature gains a lost-acknowledgement
    scenario (the store commits, then returns an error) and a
    prior-committed-field scenario; the existing refused-write scenario is
    renamed accordingly.
  - **Gate evidence at `52be0644`.** Scrutineer ran the full set sequentially
    on the committed tree: `make check-fmt` (4 s), `make lint` (Clippy four
    lanes, Whitaker two lanes, Interrogate 100%, 14 s plus cached builds),
    `make typecheck` (four configurations, 2 m 47 s), `make markdownlint`
    (spelling current, 0 issues in 13 files), `make nixie` (777 diagrams),
    `make test` (4754 passed, 12 skipped), the endpoint proof (28 verified,
    0 errors), and `make frontend-verify` (250 modules, embedded assets
    clean). Locally before the commit, `make frontend-check`, `make
    frontend-test` (621 tests), `make frontend-build`, the endpoint E2E
    scenarios (9 passed), the whole E2E suite (44 passed, 1 skipped), and
    `cs delta origin/main` were also green; CodeScene now reports 10.00 for
    both previously failing new files. Logs are
    `/tmp/{check-fmt,lint,typecheck,markdownlint,nixie,test,verus,frontend-verify}-<worktree>-2-1-1-followup.out`.
- [x] 2026-11-29: A fresh local `coderabbit review --agent` on `f1777cfe`
  returned 25 findings (3 major, 18 minor, 4 trivial). Repaired the substantive
  ones.
  - **Major — OAuth grant on a credential write.** `finish_setup` now purges a
    tool's OAuth grant as soon as the submission wrote a credential, before
    the readiness and activation branches. Previously a credential change with
    a missing required endpoint, an ambiguous later write, or an activation
    failure left the old grant alive, and a later endpoint-only edit would not
    purge it.
  - **Major — CLI setup normalization.** `axinite tool setup` now routes the
    manifest through `normalize_tool_setup` instead of reading
    `required_secrets` directly. A typed-only manifest is classified, and
    endpoint declarations are reported as requiring the web UI rather than
    silently returning success. Two regression tests cover typed-only and
    legacy manifests.
  - **Major — cross-extension drafts.** Solid resets secret drafts, endpoint
    drafts, and clear selections when the configured extension changes, ignores
    placeholder data for a different extension, and ignores a mutation
    completion that belongs to an extension no longer selected. A two-extension
    frontend test proves a clear chosen for one extension is not submitted with
    the other's save.
  - **Minor fixes.** Endpoint validation checks the canonical length after
    percent-encoding, rejects exact `home.arpa`, deprecated site-local
    `fec0::/10`, and reserved `4000::/3`; an unparsable installed capabilities
    file is an error rather than empty ready declarations; a Telegram token is
    trimmed before planning as well as before validation; the in-memory
    repository sorts before applying the batch limit; the changed-kind damage
    test asserts `Stale`; the corrupt-optional test binds the required endpoint
    first; the replacement test decrypts the retained row; the E2E handle reaps
    a killed process, the new interfaces are annotated, and the SSE test waits
    for the stream instead of sleeping; the mock backend's documented outcome
    contract now matches production; the legacy async status reload is bound to
    the panel that requested it; the new transport-error messages use Fluent
    keys in all ten locales; the architecture overview, contents index, and web
    module guide describe the actual behaviour.
  - **Deferred.** Convert `service_tests` to an `rstest` fixture is style-only
    and was not applied; the plaintext-replacement assertion added above covers
    the underlying coverage concern.
  - **Gate follow-ups.** Whitaker's 400-line limit forced
    `setup_readiness_tests` to split: the token-authoritative and activation
    tests now live in `setup_token_readiness_tests.rs`, and both new `mod
    tests` blocks carry inner documentation. The E2E mock for the configure
    panel now serves the full setup contract (`endpoints`, `ready`,
    `blockers`, and the submit response fields); the earlier partial payload
    was tolerated only by the pre-fix component. Note that the E2E server
    embeds the Solid bundle at compile time: after `make frontend-build`, the
    E2E binary must be rebuilt before rerunning, or the stale bundle is served
    and the configure panel fails for a reason that is not in the sources.
- [x] 2026-11-29: A second local `coderabbit review --agent` on `c33021e8`
  returned 26 findings (4 major, 22 minor). Repaired them.
  - **Major — removal without binding storage.** `cleanup_endpoint_bindings`
    now refuses when the manager has no binding service but the extension
    declares endpoints, because rows may exist from a run that had the
    service. Extensions without endpoint declarations still remove. Two tests
    cover both paths.
  - **Major — generated-secret race.** `SecretsStore` gained
    `create_if_absent`: PostgreSQL uses one
    `INSERT ... ON CONFLICT DO NOTHING RETURNING` statement, libSQL one
    conditional insert in a transaction, and the in-memory store holds one
    write lock across the check and insert. Auto-generation uses it and records
    `kept` when a concurrent explicit value won. The default implementation for
    other test doubles remains check-then-create.
  - **Major — grant purge timing.** The purge moved from `finish_setup` to
    `apply_setup`, immediately after the effects, so an acknowledged credential
    write purges the grant even when a later effect is ambiguous or the
    read-back fails.
  - **Major — discarded purge failures.** `purge_tool_oauth_tokens` returns a
    `Result`; a failed delete is reported in the response, `succeeded()` is
    false, and activation and OAuth start are suppressed. A delete-failing
    store test covers it.
  - **Minor fixes.** Activation readiness is token-authoritative and separate
    from auth readiness; an auth-section store error blocks readiness; public
    IPv6 is restricted to global unicast `2000::/3`; `replace` persists the
    identity's versions; the setup handler derives `ready` from the snapshot it
    projects; Solid initializes drafts only when the field set changes, ignores
    stale completions, always refreshes, disables Save until the selected
    schema loads, and translates outcome labels in all locales; the legacy
    client binds completions to the originating panel, disables inputs during
    the reload, and only re-enables buttons when it completes; the E2E listener
    is cancelled on failure; the BDD corrupt-optional scenario proves readiness
    before damaging the record; the docs describe P1–P3, the actual plaintext
    lifetime, and the approved plan state; the mock backend rejects unknown
    members, invalid endpoint URLs, and duplicate set/clear operations with the
    Rust response contract.
- [x] 2026-11-30: A third local `coderabbit review --agent` on `fa9e66a3`
  returned 16 findings (3 major, 12 minor, 1 trivial). Repaired them.
  - **Major — non-OAuth credentials.** A valid access token now satisfies only
    OAuth client fields. Any other required declared secret (for example an
    API key) remains a setup obligation in `check_tool_auth_status`,
    `setup_readiness`, and activation readiness. A test covers both the
    missing and stored API-key cases.
  - **Major — durable purge intent.** A failed OAuth purge records a
    `<tool>_oauth_purge_pending` marker. Every later submission checks it and
    retries the purge before activation, clearing the marker on success. A
    one-shot delete failure test proves the retry and the cleared marker.
  - **Major — paused-save drafts.** The Solid mutation variable now carries
    the extension name and an immutable draft captured at save time, so a
    mutation paused offline cannot resume with another extension's values.
  - **Minor fixes.** Failed-but-not-rejected submissions report a stable
    category (`state_unknown`, `write_indeterminate`, or
    `grant_cleanup_failed`); the PostgreSQL schema test runs migrations first;
    a generated secret sets the credential-changed flag; a write that may have
    committed also forces a grant purge; a tool whose capabilities cannot be
    loaded is not ready; the whole `2001::/23` IETF block is rejected; the
    backend binding contract decrypts the replaced row; `.gitattributes` pins
    LF for the mapped files; conditional creation replaces expired rows in
    memory, PostgreSQL, and libSQL; the Hindi kept label is corrected; drafts
    clear per submitted entry so newer edits survive; the legacy panel refuses
    a second in-flight submission from an Enter key; and the mock backend
    rejects undeclared and wrong-kind setup names.
- [x] 2026-11-30: A fourth local `coderabbit review --agent` on `8565d66d`
  returned 24 findings (14 minor, 10 trivial, no major). Addressed the
  behaviour-affecting ones and the hosted CI failures found on that head.
  - **Injected databases.** `Database` gained `backend_handles`, implemented by
    both backends, and `with_database` records them. Endpoint bindings are no
    longer silently unavailable when a database is injected. A libSQL test
    checks the shared handle is exposed.
  - **OAuth and removal ordering.** OAuth grant cleanup, including its pending
    marker, now runs before unregistering or deleting anything. A failed marker
    read is treated as pending so the retry reports rather than activates.
  - **Failure reporting.** Generated-secret logs distinguish `stored` from
    `kept` and log errors; a failed endpoint outcome yields
    `category = write_failed`; the legacy panel cannot be dismissed mid-submit;
    Save is disabled while a submission is pending; a rejected batch keeps the
    user's input; the mock rejects bare `?`/`#` and undeclared names.
  - **Endpoint classification cleanup.** The IPv6 predicate is now just
    "global unicast and not 6to4 or documentation", removing the unreachable
    range branches; public IPv4/IPv6 acceptance cases were added.
  - **CI fixes.** French message apostrophes use the typographic form required
    by moz-fluent-lint. `fuzz/Cargo.lock` updates tokio 1.53.0 to 1.54.1 (the
    `AsyncFd` advisory) and `tools-src/github/Cargo.lock` updates url 2.5.8 to
    2.5.9 (the `blob:` stack-overflow advisory). `AUDIT_FLAGS` ignores
    RUSTSEC-2026-0371 (unmaintained zbus_names, no patched release) and
    RUSTSEC-2026-0620 (curve25519-dalek AVX-512 only, and stable builds cannot
    select that backend). CodeScene's new-code findings were cleared by
    extracting the setup-application constructors, the replacement-scenario
    inputs, and the endpoint/mock helpers.
  - **Deferred.** The `verus/endpoint_setup.rs` and
    `extensions-preview.tsx` module sizes are pre-existing or proof-cohesion
    constraints, not defects; the mock backend's Slack `authenticated` flag is
    demo-fixture behaviour outside the setup contract.
- [x] 2026-11-30: Final local and hosted gate evidence at `da57f281`. Scrutineer
  ran all nine targets sequentially on the committed tree: `make check-fmt`,
  `make lint` (four Clippy lanes, both Whitaker lanes, Interrogate 100%),
  `make typecheck`, `make markdownlint`, `make nixie`, `make test` (4778
  passed, 12 skipped), the endpoint proof (28 verified, 0 errors),
  `make frontend-verify`, and `make rust-audit` (19 manifests, 0
  vulnerabilities, 9 allowed warnings). Hosted CI reports 45 passing checks and
  no failures, including `CodeScene Code Health Review`, `Dependency Audit`,
  `Frontend verification`, `Tests (default)`, and `E2E Tests`. The local
  CodeRabbit CLI could not review this head: the plan's 10 included reviews
  were exhausted (two rate-limit responses). The hosted CodeRabbit review
  request remains queued; it is the remaining reviewer. Logs:
  `/tmp/{check-fmt,lint,typecheck,markdownlint,nixie,test,verus,frontend-verify,rust-audit}-<worktree>-2-1-1-round6.out`.
- [x] 2026-11-30: The hosted CodeRabbit review of `ec99262f` requested changes
  with 33 comments, including five majors. Repaired them.
  - **Credential leak (major).** A failed Telegram validation could format the
    `reqwest` error containing the request URL, and that URL embeds the bot
    token. The error now strips the URL with `without_url()` before it is
    wrapped or logged.
  - **Dependency advisory (major).** The RUSTSEC-2026-0620 ignore was
    unjustified because the repository builds on nightly. `ed25519-dalek` moved
    to 3.0.0, which pulls `curve25519-dalek` 5.1.0; the ignore is gone and both
    the root and fuzz lockfiles use the patched versions.
  - **Typed declarations (major).** `find_setup_credential_names`,
    `warn_setup_without_auth`, and `warn_short_secret_prompts` now read the
    normalized declaration set, so typed-only OAuth client credentials are
    found and warned about.
  - **Missing manifest (major).** A missing tool capabilities file is again
    "no declarations, nothing unmet"; only an unparsable installed file is an
    error.
  - **Other fixes.** The CLI purges a tool's OAuth grant after a credential
    write; `CapturingStore` forwards `backend_handles`; the purge marker is
    written before the first delete; activation reports a readiness error
    instead of an empty blocker list; generated-secret lengths are bounded at
    1024 bytes; the drift check compares the digest for the exact path; the
    capabilities schema rejects unknown `setup` keys; the setup handlers log
    readiness failures and give non-planner errors the `internal_error`
    category; PostgreSQL's conditional write compares expiry with the same
    application clock as reads; the default `create_if_absent` treats expired
    rows as absent; cross-domain crypto tests derive both keys for one salt;
    the concurrent contract ties a missing result to a successful clear;
    endpoint boundary cases and E2E annotations were added; the Solid client
    binds completions to a panel generation, shows the empty notice only after
    the schema loads, and clears only settled fields; the legacy client keeps
    input for pre-write rejections and clears only for uncertain categories;
    the mock keeps `active` consistent with readiness; and the plan, user
    guide, web module guide, and tools README describe the actual behaviour.
  - **Deferred with rationale.** `service_tests` rstest parameterization is
    style-only; the snapshot non-leak assertions document a DTO surface that
    has no free-form field to leak; converting the setup DTO strings to enums
    is a wire-contract change for both clients; the E2E conftest server-env
    duplication predates this plan; and extracting the setup panel from the
    1,200-line `extensions-preview.tsx` is a separate refactor.
- [x] 2026-12-01: A hosted CodeRabbit re-review of `0bd8cec0` requested changes
  again. Repaired the remaining findings and re-ran the affected gates before
  the full gate hand-off.
  - **Readiness and auth reads.** `SetupSnapshot` now carries one
    `AuthRequirement` observed with the declarations, `check_*_auth_status`
    return `Result`, and an unreadable store is an error rather than a state;
    `channel_readiness.rs` was folded into the snapshot path.
  - **Concurrency and cleanup.** A per-(user, extension) setup lock now spans
    submission and removal cleanup; the CLI grant purge attempts all three
    entries, reports an aggregate failure with rerun guidance, and removal
    records a retry marker before its first delete.
  - **Observability.** `setup_telemetry` records bounded operation/outcome
    labels and logs failure boundaries without extension values.
  - **Tests and clients.** Added the shared conditional-create contract for
    both persistent stores, channel/tool auth branch tests, a Telegram
    request-error test, unparsable-manifest and no-write query tests, Solid
    `auth_url` opening, fenced-code markdown preservation, and legacy
    partial-outcome reconciliation.
  - **Docs.** Recorded the 0.19 migration and CHANGELOG entry, and added
    developers-guide subsections for `Database::backend_handles`,
    `create_if_absent`, and the LF/digest rule.
  - **Reconciliation.** Roadmap 2.1.1 is checked again: every acceptance
    condition holds at this head (planner, dual-backend bindings, readiness,
    both clients, proof bridge, docs, and the gate evidence above), so the
    earlier withdrawal is superseded. Any later in-scope finding reopens it.
  - **Verification so far.** `make check-fmt`, `make typecheck` (three feature
    lanes plus the GitHub tool), `make lint-clippy` (four lanes),
    `make markdownlint`, `make test-workspace` (4800 passed, 12 skipped),
    `make frontend-check`, `make frontend-test` (626 tests), and
    `make frontend-build` pass; `test_endpoint_setup.py` passes 9/9 against a
    rebuilt binary. `cs delta` reports no new function-level findings; the
    legacy `app.js` file-level metrics remain degraded as on `main`.
- [x] 2026-12-01: Final gate evidence at `52d79678`, produced by the scrutineer
  on the clean committed tree: `make check-fmt`; `make lint` (four Clippy
  lanes, both Whitaker lanes, Interrogate 1810/1810); `make typecheck` (four
  lanes); `make markdownlint`; `make nixie`; `make test` (4802 passed, 12
  skipped); `make verus` (4 verified, 0 errors) and the endpoint proof (28
  verified, 0 errors); `make frontend-verify`; `make rust-audit` (0
  vulnerabilities); `make test-workflow-contracts` (2123 passed, 11 skipped);
  `make test-github-tool`; `make test-libsql-transport`; the metrics-gated
  telemetry tests (2 passed); and E2E (44 passed, 1 skipped, including the 9
  endpoint scenarios). Logs: `/tmp/*-ab69994d-2-1-1-final4.out`. The inline
  review replies and the hosted re-review remain.
- [x] 2026-12-02: The hosted re-review of `dc4e536d` raised eight inline
  findings and four pre-merge checks. Repaired:
  - **Domain port.** Removed `Database::backend_handles`; the backend now
    builds `secrets_store(crypto)` and `endpoint_binding_repository()` from
    its own connection, the app builder no longer captures handles, and
    `EndpointBindingService` takes an `Arc<dyn BindingCrypto>` port.
  - **Crash durability.** A WASM tool's purge obligation is recorded with
    `create_if_absent` before the first credential write and cleared only
    after the purge; pending state is read on restart by
    `check_tool_auth_status` and `tool_token_valid`.
  - **Provider seam.** Telegram validation is keyed by the declared
    `telegram_bot_token` field, and a rejected token returns the stable
    `token_rejected` category with a value-free message.
  - **Clients.** OAuth URLs require HTTPS, the legacy configure maps are
    prototype-free, and fenced markdown follows CommonMark closing rules;
    the bundle was regenerated.
  - **Docs and tests.** Updated the ExecPlan status and milestones, added the
    RFC 0004 addendum, documented the Verus bridge scope and the process-local
    lock, and added state-unknown, grant-marker, listing, counter, provider,
    URL, and fence regression tests.
  - **Splits.** `setup_effects`, `setup_grant`, and `service_crypto` keep the
    affected modules under Whitaker's 400-line limit; `prepare_setup` and
    `record_grant_obligation` keep `apply_setup` below the complexity limit.
  - **Evidence so far.** `make test` (4808 passed, 12 skipped), `make lint`
    (Clippy lanes and Whitaker), `make typecheck`, `make check-fmt`,
    `make markdownlint`, the frontend gates (632 tests), both Verus runs
    (4/0 and 28/0), `make rust-audit` (0 vulnerabilities), and E2E
    (44 passed, 1 skipped) on the working tree. The final committed-tree
    scrutineer run and the hosted re-review remain.
- [x] 2026-12-04: Rebased onto `main` at `7fb164b3` (Ed25519 advisory fix);
  lockfiles were reconciled to the target's `ed25519-dalek 3.0.0` state. The
  hosted re-review of `6be8c6aa` raised five findings and five pre-merge checks:
  - **Grant reconciliation.** Re-authorizing a tool removes the stale grant and
    its purge marker before storing the new grant, so a later submission
    cannot delete a grant the user has just approved. A marker-read failure
    after a credential write is reported through `settle_setup` with the
    field outcomes retained.
  - **Provider checks.** Telegram 429 is an unavailable check, not a rejected
    token. `oauth_grant_configured` is fallible and its kind/capabilities
    errors stop the submission before a write; the display-only kind lookup is
    renamed.
  - **Domain boundaries.** Manifest normalization moved to the manager as the
    adapter composition layer, `BindingCrypto` has no implementation in the
    domain tree, and the environment read is recorded as an ADR exception.
  - **Clients and docs.** Chat-card OAuth links require HTTPS, the RFC states
    the optional-field rule, the RFC/guide/migration/user-guide records cover
    removal and the audit exception, and the E2E setup now uses an
    out-of-worktree virtualenv.
  - **Tests.** Added activation success/failure and OAuth URL tests, SSE
    publication tests, grant reconciliation and kind-gate tests, and the OAuth
    read-back case. The E2E synthetic `.wasm` marker cannot activate, so
    activation success is covered by the manager tests instead.
- [x] 2026-12-05: The hosted review of `3d0eec57` raised fourteen findings and
  four pre-merge checks; addressed in `64d6e36a`. The follow-up review of
  `64d6e36a` then raised six findings and three pre-merge checks, addressed in
  the working tree:
  - **Reserved names.** `SetupError::ReservedFieldKey` distinguishes the
    reserved `*_oauth_purge_pending` suffix, checked case-insensitively because
    stored names fold case. A mixed-case regression case is present.
  - **Provider boundary.** The Telegram validator is scoped by extension name,
    owns token normalization through a port hook, and reports the domain
    category `token_rejected`; the transport renders its user message.
  - **Readiness.** `SetupSnapshot::kind()` is used instead of a second kind
    lookup, the environment lookup is injected (`EnvironmentLookup`), and an
    absent optional field remains the only optional exemption. Setup messages
    are rendered in the HTTP handler from a value-free outcome kind.
  - **Grant command.** The grant obligation and purge methods moved to the
    grant module; `apply_setup` calls them as a separate command unit.
  - **Tests and docs.** Added same-extension panel-generation coverage, a
    snapshot-kind readiness test, case-insensitive reserved-name coverage, and
    corrected the migration and ADR wording. The OAuth client-field naming
    rule is recorded as an application policy.
  - **Gate evidence for the working tree.** `make test` ran 4830 tests with
    12 skipped; the all-features `setup_telemetry_tests` passed; the release
    binary built; the browser E2E suite passed 44 with 1 skipped. The rest of
    the suite — format, Markdown lint, typecheck, Whitaker, Interrogate,
    all four Clippy lanes, Verus (4/0 and 28/0), rust-audit (0
    vulnerabilities) and the 636-test frontend check — was green on the same
    tree. `serde_json` moved to 1.0.157 in the root, fuzz, tools and channels
    locks to clear RUSTSEC-2026-0649/0650.
- [x] 2026-12-08: Completed the fifth review round's pre-merge checks.
  `ExtensionSetupSubmitResponse` now carries `readiness_known`, so a failed
  snapshot or readiness read reports unknown readiness instead of
  `ready: false` beside empty endpoints and blockers. Added HTTP contract tests
  for the `state_unknown`, `write_indeterminate`, and `grant_cleanup_failed`
  categories, the unreadable-store and readiness-recompute paths, Solid UI
  tests for a rejected batch (drafts kept) and a transport failure (only
  unchanged submitted entries cleared, unknown-outcome message shown), and
  legacy DOM tests for the clear-and-reload recovery and the unknown-outcome
  toast.
- [x] 2026-12-10: Closed the remaining boundary findings from the review
  conversation. `SetupProviderValidator::normalize` now receives the extension
  name, and the Telegram adapter trims its credential only for `telegram`; a
  regression test proves another extension keeps a telegram-named value
  verbatim. Completed setup messages no longer originate in the manager:
  `setup_activation` reports a value-free `CompletedOutcome`, and the web
  transport renders the sentence in a new `setup_messages` module, which also
  keeps the handler at 314 lines after the split. The Solid transport test now
  edits an already submitted field in flight. Gate evidence on the final tree:
  typecheck; `make test` 4836 passed/12 skipped (before the mechanical handler
  split, which the 15 focused handler tests and the rebuilt-binary E2E run
  cover); `make lint-clippy` 4/4; stable Whitaker lib, workspace
  `--all-targets --all-features`, and github-tool checks; E2E 44/1; frontend
  636 + 2. The local `make lint` Whitaker step was contaminated by a co-tenant
  checkout of the Whitaker suite on an unreleased feature branch, so the gate
  was rerun against the installed stable suite with the same driver.
- [x] 2026-12-11: Addressed the sixth hosted review's eight inline findings
  and two pre-merge checks. The readiness environment dependency now uses the
  startup `EnvContext` snapshot (removing the extra `EnvironmentLookup` port),
  and OAuth credential resolution and token discovery read the same snapshot.
  External authentication takes the per-extension setup lock, so it cannot
  clear a submission's purge obligation between the pre-write marker and the
  credential write; the process-local limitation is documented on `auth` and
  `apply_setup`. `tool_token_valid` is fallible and surfaces unreadable stores
  and purge markers. `setup_schema` is split into snapshot loading, readiness
  policy, and submission planning; the Telegram adapter moved to
  `src/extensions/setup/telegram.rs`; the completion messages use `concat!`
  templates and document their parameters. The mock backend reports known
  readiness for planner rejections, and the bridge record maps the moved
  readiness symbols.

- [x] 2026-12-12: Replayed the feature onto main `e5e477b8` as one commit
  after the Monty merge made the per-commit replay conflict across the docs and
  the proof workflow. The confidential endpoint ADR is now 0017 (main's 0016
  records Monty execution); the developer guide keeps Monty as section 42 and
  setup as section 43. Addressed the seventh review's inline findings and four
  pre-merge checks: canonical extension names at setup and removal, fallible
  scope-record reads, conservative removal when binding storage is absent for a
  tool or channel, a distinct activation-succeeded-but-auth-failed outcome,
  provider-port documentation and the adapter moved to
  `src/extensions/adapters/`, mapping `setup_readiness.rs` in the bridge and
  `.gitattributes`, mock duplicate-clear rejection and submitted-only secret
  outcomes, CommonMark backtick info-string handling, and setup observability
  (bounded counters for read-back/secret-status/submission outcomes, an
  apply-duration histogram, and an `endpoint_setup.apply` span). Added the
  legacy modal, capability-warning tracing, and setup-message unit tests.
- [x] 2026-12-12 (later): Addressed the eighth review's five inline findings
  and five pre-merge checks. Exact installed names now win over cased WASM
  aliases in setup, removal, and authentication (with a cased-alias lock test);
  the P3 bridge symbol maps `field_status_ok`; Markdown fences accept up to
  three spaces of indentation and tilde fences while rejecting a repeated fence
  character in the info string; the reserved purge-marker suffix moved from the
  domain key validator into manifest normalization; provider-boundary
  documentation now states that both hooks may receive endpoint-bearing values
  and that adapters must not log, return, or persist them; module-level docs
  name each helper's role and callers; setup telemetry distinguishes provider
  outages (`unavailable`) from planner rejections and records removal outcomes;
  and the legacy overlay listener, telemetry, and real-response value-free
  tests were added.

## Surprises & discoveries

The supported legacy UI is still live; updating only Solid would break setup.
The Solid setup input was `type="text"` and uncontrolled until the follow-up
review; both clients now mask credentials and clear submitted values.
`save_setup_secrets` can purge OAuth tokens after activation, so endpoint-only
updates cannot reuse that flow unchanged. Existing secret encryption has no
associated-data scope binding. `make all` includes spelling beyond the three
Rust gates described in some guidance. At the original inspection no Verus
proof tree was found. PR #492 now provides `verus/tooling_smoke/main.rs`, the
standalone Kani smoke crate, shared Make targets, runner integration tests, and
formal-verification CI. These establish tooling contracts, not endpoint or
runtime correctness.

M1 implementation findings. `url::Url::to_string` appends a trailing `/` to a
bare origin, so canonical expectations must use `https://example.com/`.
`Ipv4Addr::is_reserved` is unstable on the pinned Verus/Rust toolchain; the
numeric-range checks cover 240.0.0.0/4 explicitly. Verus needs `implies` with
an explicit trigger on the checked term for singleton index reasoning, and
`seq![..]` literals need an explicit `subrange(..) =~= Seq::empty()` assertion
before a recursive sequence function reduces. The whole readiness predicate was
therefore defined recursively over `Seq` rather than as a quantifier, which
makes the required/optional witnesses deterministic.

Whitaker enforces a 400-line module limit, at most two branches per `if`,
`while`, or match-guard predicate, and a bumpy-road complexity signal. The
first M1 shape failed all three: `model.rs` and `policy.rs` exceeded the line
limit, `is_public_ipv4`/`is_public_ipv6` and three test match guards carried
three or more branches, and planner nesting raised the bumpy-road signal. Named
predicate helpers, single-purpose effects, and contract-scoped test modules
resolved the findings; `axiom_seq_new_len`/`axiom_seq_new_index` were also
deprecated in the pinned Verus and renamed to `lemma_seq_new_*`.

M2 implementation findings. `SecretsCrypto` had no associated-data surface, so
endpoint sealing was added as a child module of `crypto` that reuses the
master-key field and derives with a distinct HKDF info string. Keeping the
credential `encrypt`/`decrypt` methods untouched preserves existing ciphertext
and proves cross-domain opening fails in both directions. The repository port
is a handwritten dyn/native pair rather than `impl_db_forwarders!` because that
macro is private to `src/db/forwarders.rs` and fixed to `DbFuture` and
`DatabaseError`; the secrets-store precedent has the same shape. PostgreSQL
uses single-statement `ON CONFLICT` upserts and libSQL uses the same statement
with its own dialect; neither needs a transaction because each mutation is one
statement. The shared contract caught a test-side assumption that a row always
exists after a concurrent replace/clear; the settled state is legitimately
`Missing` or `Configured`, so cleanup now uses `delete_scope` and does not
assert a row count.

The `ci` nextest profile includes `trybuild`, whose
`db_surface_compile_contracts` test builds a fixture workspace. Under a
saturated compile-admission pool that fixture waits for slots inside the test,
and `.config/nextest.toml`'s 2400-second slow timeout then terminates it. The
timeout is a scheduling outcome, not a compile-contract failure: the log shows
package-cache and admission waits and no fixture diagnostic. `make test` uses
the `default` profile, which excludes `trybuild`, so only the matrix lane
observes this. A third attempt reused a completed 11-minute fixture-project
build and reached the first fixture file before the same bound fired, so the
remaining cost is nested fixture compilation and execution rather than the
dependency graph. Re-run the matrix on a less contended host rather than
raising the repository's bound. Recording a rejected token verbatim in this
document also re-triggers the spelling gate, so report such corrections by
description.

The host's `whitaker` launcher changed underneath this worktree on 2026-11-19:
`~/.local/bin/whitaker` now delegates to `whitaker-installer run` and selects
`~/.local/share/whitaker/lints/.../libwhitaker_suite@nightly-2026-05-28.so`,
whereas the earlier passing runs used the launcher that pinned
`~/.local/share/dylint/lib/nightly-2026-05-28/release`. The two suite builds
are different binaries, and the newer one reports `bumpy-road-function` in four
pre-existing functions that the older suite passed. The findings are real
nested clusters, so they were fixed by extraction rather than suppressed. A
lint gate's verdict can therefore move with the host's suite selection, quite
independently of the candidate diff; confirm which suite the launcher selects
before treating such a finding as newly introduced.

## Decision log

2026-11-29: Public setup readiness is `SetupSnapshot` plus the existing auth
requirement, expressed once as `ExtensionManager::setup_readiness`, rather than
`SetupSnapshot::ready` alone. C4 requires the existing authentication
requirements to participate in readiness, and the auth-less snapshot could not
express that. Endpoint blockers always apply, so a valid token cannot bypass a
missing endpoint. Activation stays a separate gate because a tool that has just
had a credential written must be able to activate before its OAuth flow starts.

2026-11-29: `activate()` refuses while the setup snapshot is not ready. The
plan requires readiness before activation ("after clear, recompute readiness
before activation"), and the live tool and channel adapters had no readiness
input. The refusal names blockers by declaration, never by value.

2026-11-29: Removal cleans endpoint bindings before deleting extension files.
The reverse order made a cleanup failure unrecoverable: the retry could no
longer determine the extension's kind, because `determine_installed_kind` keys
off the `.wasm` file. C3 requires removal failure to be reported and retried
explicitly, which needs a retry that can still find the extension.

2026-11-18: Allocate PostgreSQL `V19__endpoint_bindings.sql` and libSQL
incremental version 19 for the binding table. The schema is
`(user_id, extension_name, endpoint_name)` unique, with `endpoint_kind`,
`envelope_version`, `validation_policy_version`, `encrypted_value`, and
`key_salt`; there is no plaintext URL or origin column. The table is added to
both `migrations/libsql_schema.sql` for fresh databases and
`INCREMENTAL_MIGRATIONS` for upgrades, matching the V18 precedent. Version 17
remains deliberately absent on libSQL for the documented BIGINT no-op.

2026-11-18: Keep endpoint crypto on `SecretsCrypto` as distinct
`encrypt_endpoint_binding`/`decrypt_endpoint_binding` methods with a separate
HKDF info string and caller-supplied associated data. This satisfies ADR 0017's
domain-separation requirement without changing the credential envelope or
introducing a second key holder. Status reads check each declared row's kind
and version before attempting decryption, and classify `Stale` (kind, envelope,
or policy mismatch), `Corrupt` (authentication or decoding failure after those
checks), `Missing`, and a repository error as separate states.

2026-11-17: Renumber this proposal to ADR 0016. Upstream ADR 0015 now records
the audited unsafe boundaries and is referenced across manifests, scripts, and
workflow contracts, so the unmerged proposal yields the number. The earlier
entries below record the 0015 assignment as it stood at the time.

2026-11-12: Reuse the shared Verus/Kani runner, pins, Make targets, integration
tests, and existing CI jobs from PR #492. Endpoint proof selection must be
explicit; a smoke proof success is not evidence for P1–P3. The scope and
approval boundary are unchanged. Preserve upstream ADR 0014 and assign this
proposal ADR 0015 in the new `docs/adrs/` layout.

2026-10-20: Choose a dedicated encrypted endpoint store with scope-bound
authentication; reuse crypto mechanics without assigning credential semantics
to endpoint configuration. See ADR 0017.

2026-10-20: Define offline structural validation and defer connection-time
network policy to 2.1.2. This avoids introducing an unsafe setup-time HTTP
client and makes the meaning of Configured explicit.

2026-10-20: Select pure routing, scoped updates, and safe projection as proof
obligations. Database, crypto, parser, and UI integration remain independently
tested. Proof statements here are hypotheses, not pre-approved solver code.

2026-10-20: Preserve deployed manifest formats, migrate internal DTO consumers
together, and expose partial I/O outcomes instead of pretending the separate
credential and endpoint stores share a transaction.

2026-10-20 expert revision: Pandalump and Wafflecat identified aliased
destinations and an unhealthy API/UI milestone split. Unify field/destination
identity and make the cutover one gated M3 commit. Telefono required policy
version authentication and declaration-evolution checks. Doggylump and Buzzy
Bee required indeterminate write outcomes, authenticated status reads, bounded
work, and explicit retry semantics. Dinolump required a concrete proof-bridge
maintenance contract. Preserve the trade-off: a narrow store and last-commit
wins remain simpler than a vault or distributed transaction coordinator, with
uncertainty and concurrent overwrite made explicit.

## Outcomes & retrospective

The review-ready plan and proposed ADR capture the requested contracts, proof
sketch, implementation sequence, tests, and documentation obligations. Wyvern
reconnaissance and all six expert perspectives are complete; follow-up review
confirmed their findings resolved. Publication evidence belongs in the draft
PR, including direct candidate Markdown lint because the Makefile target only
selects committed changes. Explicit approval was granted on 2026-11-18, and the
implementation landed in milestones M1-M5: typed declarations and the planner,
dual-backend encrypted bindings, the manager service and web contract, both
interfaces, the tested model bridge, E2E evidence, and the documentation set.
Roadmap 2.1.1 is checked because every acceptance condition holds. The
proof-bridge and evidence follow-ups that caused an earlier withdrawal are
resolved in the committed tree; any later in-scope finding reopens the check.

PR #450 was squash-merged to `main` on 2026-12-13 as `e9318042`. The final head
`128e1781` carried 44 green hosted checks, CodeRabbit recorded `APPROVED`, and
every one of the 101 review threads was reconciled and resolved. The post-merge
`Run Tests`, `Frontend`, `Formal Verification`, and `Code Coverage` jobs all
succeeded on the landed commit.

## Research references

Primary references consulted through Firecrawl on 2026-10-20:

- [GoogleTest Rust interoperability](https://github.com/google/googletest-rust#interoperability)
  documents use with `rstest`; use fatal `assert_that!` where no non-fatal
  runner integration is needed. Do not rely on an extracted summary's
  attribute-order advice instead of the actual upstream example.
- [WHATWG URL standard](https://url.spec.whatwg.org/), especially host parsing
  and URL serialization, motivates validation after parsing numeric hosts and a
  single canonicalizer. Parsing is not a network authorization decision.
- [Verus guide](https://verus-lang.github.io/verus/guide/) defines the
  spec/proof/exec separation and scope of executable correctness claims.
- [rust-prover-tools](https://github.com/leynos/rust-prover-tools) supplies
  the shared install/run workflow now imported by PR #492. Reuse the checked-in
  pins and checksums; do not copy an example pin or install a second runner.
