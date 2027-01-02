CARGO_RESOLVED := $(shell command -v cargo 2>/dev/null || printf '%s' "$$HOME/.cargo/bin/cargo")
# Some CI environments export CARGO as an empty string; treat that as unset.
ifeq ($(strip $(value CARGO)),)
override CARGO := $(CARGO_RESOLVED)
endif
# Keep resolved executable paths as one shell argument, including paths with
# spaces, literal dollar signs, or shell metacharacters. The replacement is
# the POSIX single-quote escape sequence for an embedded single quote.
shell_quote = '$(subst ','"'"',$(1))'
CARGO_COMMAND := $(call shell_quote,$(value CARGO))
NEXTEST ?= $(CARGO_COMMAND) nextest
BUNX ?= $(shell command -v bunx 2>/dev/null || printf '%s' "$$HOME/.bun/bin/bunx")
TEST_FEATURES ?= --features test-helpers,embedded-postgres
NEXTEST_PROFILE ?= default
MARKDOWNLINT_BASE ?= origin/main
CARGO_AUDIT_SUBCOMMAND ?= audit
ifeq ($(strip $(value CARGO_AUDIT)),)
CARGO_AUDIT_COMMAND := $(CARGO_COMMAND) $(call shell_quote,$(value CARGO_AUDIT_SUBCOMMAND))
else
CARGO_AUDIT_COMMAND := $(value CARGO_AUDIT)
endif
WHITAKER ?= whitaker
# The development build standard (concordat rule `rust-build-defaults`): the
# `mold` linker and the parallel `rustc` frontend (`-Zthreads=8`) on the pinned
# nightly. `.cargo/config.toml` carries both, so a bare `cargo build` takes them
# too and there is no slower path to choose. The Cranelift backend is refused;
# see the "Cranelift" section of docs/developers-guide.md. The toolchain is not
# pinned separately: the standard uses the nightly in `rust-toolchain.toml`.
RUST_TOOLCHAIN_FILE ?= rust-toolchain.toml
MOLD_VERSION_FILE ?= tools/mold/VERSION
MOLD_SHA256SUMS_FILE ?= tools/mold/SHA256SUMS
BUILD_TOOLS_PREFIX ?= $(HOME)/.local
# Exported rather than interpolated into recipes: Make hands an exported
# variable to the child process directly, so a path containing a quote cannot
# break the command line the shell parses.
export RUST_TOOLCHAIN_FILE MOLD_VERSION_FILE MOLD_SHA256SUMS_FILE BUILD_TOOLS_PREFIX
# `make install-build-tools` unpacks the pinned `mold` here. Putting its `bin/`
# first makes the pinned release win over a distribution one, for the check and
# for `-fuse-ld=mold` alike. It follows CARGO_RESOLVED above on purpose: Cargo
# is looked up on the caller's PATH, not on this one.
export PATH := $(BUILD_TOOLS_PREFIX)/bin:$(PATH)

# No development recipe assigns `RUSTFLAGS`, so `cargo` reads the standard from
# `.cargo/config.toml` on every such route. Cargo selects a single `rustflags`
# source, and an assigned `RUSTFLAGS` outranks every `rustflags` table in that
# file. A recipe that assigned one would therefore have to restate the standard
# (`-Zthreads=8` and, on Linux, `-Clink-arg=-fuse-ld=mold`). Only the routes
# that exclude it on purpose assign `RUSTFLAGS`:
#
# - Release and packaging builds take neither the parallel frontend nor
#   `mold`. Assigning `RUSTFLAGS` at all, even to an inherited empty value,
#   displaces the configuration's `rustflags` tables, which is the whole
#   mechanism. The release profile names no codegen backend, so nothing else
#   is needed. `RELEASE_RUSTFLAGS` is that assignment.
# - Whitaker lints under the toolchain its installer manages, so it takes none
#   of the standard. Its `RUSTFLAGS="-D warnings"` literal displaces the
#   configuration's `rustflags` (see `lint-whitaker`).
#
# tests/workflow_contracts/build_standard_make_test.py evaluates every Cargo
# invocation these recipes emit and holds all of the above.
RELEASE_RUSTFLAGS = RUSTFLAGS="$${RUSTFLAGS-}"
NIXIE ?= nixie
UV ?= uv
UV_ENV = UV_CACHE_DIR=.uv-cache UV_TOOL_DIR=.uv-tools
# Pin the resolved commit so uv does not need to refresh a movable tag.
TYPOS_CONFIG_BUILDER_REVISION ?= c8a4f95d7cf7f6a1b7517f2775d122d47d5721eb

# The CV-005 CodeScene contracts live in shared-actions and run from a full
# commit, so a fix is a pin bump. `.github/cv005.toml` holds this repository's
# only parameters.
CV005_CONTRACTS_REF ?= 1b303411d7a667fb0e0054bdc97cb19a9ccc15da
CV005_CONTRACTS = $(UV_ENV) $(UV) tool run --python 3.13 \
	--from 'git+https://github.com/leynos/shared-actions@$(CV005_CONTRACTS_REF)\#subdirectory=packages/cv005-contracts' \
	cv005-contracts
TYPOS_CONFIG_BUILDER = $(UV_ENV) $(UV) tool run --python 3.14 --from \
	"git+https://github.com/leynos/typos-config-builder.git@$(TYPOS_CONFIG_BUILDER_REVISION)" \
	typos-config-builder
# Provers are developer tools, isolated from the application's Cargo graph.
PROVER_TOOLS_SOURCE ?= git+https://github.com/leynos/rust-prover-tools@b7e3c3e1b42f74b0b4742367f2972f813f66d69c
PROVER_TOOLS ?= $(UV) tool run --python 3.14 --from $(PROVER_TOOLS_SOURCE) prover-tools
KANI_VERSION_FILE ?= tools/kani/VERSION
KANI_HOME ?= $(CURDIR)/.cache/kani/home
KANI_BIN_DIR ?= $(CURDIR)/.cache/kani/bin
KANI_CACHE_DIR ?= $(CURDIR)/.cache/kani/downloads
# Left unset by default: the prover CLI derives the installation from the pin
# at the Kani command boundary, so an unusable pin fails that command instead
# of silently expanding to an empty version for every target.
KANI_INSTALLATION ?=
KANI_PROOF_DIR ?= $(CURDIR)/tests/verification/kani-smoke
VERUS_VERSION_FILE ?= tools/verus/VERSION
VERUS_CHECKSUM_FILE ?= tools/verus/SHA256SUMS
# One entry point proves the shared tooling contracts; the other proves the
# capability projection production ships. Set VERUS_PROOF_FILE to a single
# path, or VERUS_FLAGS to a full selection, to override the list.
VERUS_PROOF_FILE ?=
VERUS_PROOF_FILES ?= verus/tooling_smoke/main.rs verus/monty_capabilities.rs
# `VERUS_FLAGS` is a shell-quoted list: the prover CLI splits it as one would a
# command line. A configured path is one argument whatever spaces it holds, so
# it is quoted as a whole rather than expanded as a Make word list. Iterating
# the default list is safe because those paths contain no spaces.
VERUS_FLAGS ?= $(if $(strip $(VERUS_PROOF_FILE)),--proof-file $(call shell_quote,$(VERUS_PROOF_FILE)),$(foreach proof,$(VERUS_PROOF_FILES),--proof-file $(call shell_quote,$(proof))))
Z3_INSTALL_DIR ?= $(CURDIR)/.cache/z3/4.16.0
export PROVER_TOOLS KANI_VERSION_FILE KANI_HOME KANI_BIN_DIR KANI_CACHE_DIR KANI_INSTALLATION KANI_PROOF_DIR
export VERUS_VERSION_FILE VERUS_CHECKSUM_FILE VERUS_PROOF_FILE VERUS_FLAGS Z3_INSTALL_DIR

WASM_SHARED_TARGET_DIR ?= $(if $(CARGO_TARGET_DIR),$(CARGO_TARGET_DIR),target/wasm-extensions)
LIBSQL_TRANSPORT_TARGET_DIR := $(if $(CARGO_TARGET_DIR),$(CARGO_TARGET_DIR),target)
GITHUB_TOOL_MANIFEST := tools-src/github/Cargo.toml
KANI_SMOKE_MANIFEST := tests/verification/kani-smoke/Cargo.toml
# The Monty helper is an out-of-workspace package: Monty 1.6.0 needs Rust 1.98
# while the workspace MSRV lane checks 1.95. Cargo discovers
# `crates/monty-helper/.cargo/config.toml` from the working directory, not from
# `--manifest-path`. Running from the package directory is therefore required,
# not stylistic: `nextest` does not forward a global `--config` to the Cargo it
# runs, so a `--config` form would compile Monty without its recursion floor.
# `tests/workflow_contracts/build_standard_make_test.py` parses this form.
MONTY_HELPER_DIR := crates/monty-helper
MONTY_HELPER_MANIFEST := $(MONTY_HELPER_DIR)/Cargo.toml
MONTY_HELPER_CARGO := cd $(MONTY_HELPER_DIR) && $(CARGO_COMMAND)
# The recursion floor is a property of compiling Monty, not of the profile, so
# a release-profile helper build still needs it. Assigning `RUSTFLAGS` is how a
# release build excludes the development standard (see the comment above), and
# the assignment carries the floor for this package alone.
MONTY_HELPER_RELEASE_RUSTFLAGS = RUSTFLAGS="-Zmin-recursion-limit=1024 $${RUSTFLAGS-}"

GITHUB_TOOL_WASM_TARGET := wasm32-wasip2
# Keep audit ignores centralized and remove each one as soon as the triggering
# transitive dependency is upgraded.
# RUSTSEC-2025-0141: bincode 1.3.3 is unmaintained via libsql. Track removal
# in https://github.com/leynos/axinite/issues/211.
# RUSTSEC-2024-0370: proc-macro-error 1.0.4 is unmaintained via
# rstest-bdd-macros. Track removal in
# https://github.com/leynos/axinite/issues/212.
# RUSTSEC-2026-0235: rkyv 0.7.46 is an optional rust_decimal dependency. No
# Axinite feature enables rust_decimal's rkyv feature; remove when rust_decimal
# no longer records rkyv <0.8.17 in its published dependency metadata.
# RUSTSEC-2026-0258: h2 0.3.27 is required by libsql 0.9's remote-replica
# client stack. Remote replicas are supported, so remove when libsql no longer
# requires h2 <0.4.16.
# RUSTSEC-2026-0192: ttf-parser 0.25.1 is unmaintained, via pdf-extract 0.12
# -> lopdf 0.42. pdf-extract 0.12.1 still requires lopdf ^0.42, and only lopdf
# 0.45 moves to skrifa, so no fixed path exists; remove when pdf-extract
# depends on lopdf without ttf-parser. scripts/verify_audit_ignore_paths.py
# refuses this ignore if ttf-parser gains any other dependency path.
# RUSTSEC-2026-0391, 0398, 0403 and 0410 are reported through
# wasmtime-internal-cache 48.0.7's zstd 0.13.3 dependency. Its cache calls only
# zstd::encode_all/decode_all: it does not call the affected with_context or
# seekable APIs, and decode_all is explicitly unaffected by 0403. The dependency
# disables zstd defaults, including seekable and legacy support. 0410 applies
# only when zstd-sys is built for wasm32; Wasmtime is a host runtime here.
# scripts/verify_audit_ignore_paths.py keeps all three packages exclusive to
# wasmtime-internal-cache. Remove these exceptions when that cache dependency
# no longer reports the advisories or its use changes.
# kuchikikiki 0.9.2 is yanked via readabilityrs. cargo-audit exposes no
# advisory ID to ignore for this warning; track removal in
# https://github.com/leynos/axinite/issues/214.
# RUSTSEC-2026-0371 marks zbus_names unmaintained. It is pulled in only by the
# Linux D-Bus credential-store path (zbus -> secret-service); the advisory has
# no patched release, so removal means dropping that integration. The crate is
# not on the endpoint-setup path. Revisit when zbus_names is replaced.
# RUSTSEC-2026-0709: rquickjs-sys 0.9.0 vendors a quickjs-ng with
# use-after-free bugs, via readability-js (the newest, 0.1.6, still needs
# rquickjs 0.9). Page HTML is passed to its bundled parser as a string
# argument; axinite does not evaluate page scripts. Ignored only through
# readability-js, until 31 March 2027:
# https://github.com/leynos/axinite/issues/881.
# RUSTSEC-2026-0733: eventsource-stream 0.2.3 panics on a leading byte order
# mark, via rig-core 0.39; no release fixes it. axinite calls only
# CompletionModel::completion (src/llm/rig_adapter/request.rs), and rig-core
# 0.39 uses the parser only in its streaming modules, so this ignore MUST go if
# axinite starts to stream through rig. Ignored only through rig-core, until
# 31 March 2027: https://github.com/leynos/axinite/issues/882.
AUDIT_FLAGS ?= \
	--ignore RUSTSEC-2025-0141 \
	--ignore RUSTSEC-2024-0370 \
	--ignore RUSTSEC-2026-0391 \
	--ignore RUSTSEC-2026-0398 \
	--ignore RUSTSEC-2026-0403 \
	--ignore RUSTSEC-2026-0410 \
	--ignore RUSTSEC-2026-0371
RUST_DECIMAL_AUDIT_FLAGS := \
	--ignore RUSTSEC-2026-0235
LIBSQL_AUDIT_FLAGS := \
	--ignore RUSTSEC-2026-0258
PDF_EXTRACT_AUDIT_FLAGS := \
	--ignore RUSTSEC-2026-0192
RQUICKJS_AUDIT_FLAGS := \
	--ignore RUSTSEC-2026-0709
EVENTSOURCE_AUDIT_FLAGS := \
	--ignore RUSTSEC-2026-0733

.PHONY: prepare-nested-tests warm-test-cache all build install-build-tools check-build-tools install install-monty-helper install-with-overrides sync-local-wasm-overrides build-github-tool-wasm fmt check-fmt typecheck lint lint-clippy lint-whitaker markdownlint spelling nixie audit rust-audit test test-workspace test-github-tool test-libsql-transport lint-libsql-transport test-cargo test-matrix test-matrix-cargo test-workflow-contracts test-monty-helper test-monty-e2e test-monty-bdd test-monty-release release-monty clean frontend-install frontend-build frontend-verify frontend-check frontend-test frontend-full frontend-stub

# `make fmt` and `make check-fmt` call mdtablefix directly. `--git` selects the
# Markdown files Git tracks and `--include-untracked` adds the untracked files
# Git does not ignore, so a new document is formatted before it is staged.
# Both modes need mdtablefix 0.6.0 or later; CI pins the version at the
# install-mdtablefix step.
MDLINT ?= $(shell command -v markdownlint-cli2 2>/dev/null || printf '%s' "$$HOME/.bun/bin/markdownlint-cli2")
MDTABLEFIX ?= mdtablefix
MDTABLEFIX_SELECT = --git --include-untracked
MDTABLEFIX_RULES = --wrap --renumber --breaks --ellipsis --fences

all: check-fmt lint test spelling

.PHONY: install-kani kani-check kani kani-full install-verus install-z3 verus formal-pr

install-kani kani-check install-verus install-z3 verus:
	@python3 scripts/prover_cli.py $@

kani kani-full: kani-check
	@python3 scripts/prover_cli.py $@

.PHONY: test-monty-proof-mutations
test-monty-proof-mutations: check-build-tools
	$(CARGO_COMMAND) test -p monty-capabilities --test proof_mutations -- --ignored --nocapture

formal-pr:
	@$(MAKE) kani
	@$(MAKE) verus

# Build the workspace as the standard development build: every target, with the
# test features, so a build that passes here is one `make test` can start from.
build: check-build-tools
	$(CARGO_COMMAND) build --all --all-targets $(TEST_FEATURES)

# Provision the pinned build tools (the `mold` linker and the pinned nightly
# with its components). Idempotent; CI runs it before every suite that
# compiles. The check below is the same list as a read-only probe.
install-build-tools:
	./scripts/install-build-tools.sh

# Fail with an installation hint, before Cargo runs, when a tool the standard
# needs is missing or drifted from its pin. Never falls back to a slower build.
check-build-tools:
	./scripts/check-build-tools.sh

BUN ?= $(shell command -v bun 2>/dev/null || printf '%s' "$$HOME/.bun/bin/bun")
FRONTEND_DIR := web-src
FRONTEND_DIST := $(FRONTEND_DIR)/dist
FRONTEND_EMBED_DIR := src/channels/web/static/solid

frontend-install:
	cd $(FRONTEND_DIR) && $(BUN) install --frozen-lockfile

# Build the SolidJS app and refresh the embedded copy served by the gateway.
frontend-build: frontend-install
	cd $(FRONTEND_DIR) && $(BUN) run build
	rsync -a --delete $(FRONTEND_DIST)/ $(FRONTEND_EMBED_DIR)/

# Fail when the committed embedded assets are stale relative to web-src.
frontend-verify: frontend-build
	git diff --exit-code -- $(FRONTEND_EMBED_DIR) || 		{ echo "error: $(FRONTEND_EMBED_DIR) is stale; commit the output of 'make frontend-build'" >&2; exit 1; }

# Static checks and unit suites for the browser workspace. `semantic`
# covers the classlist, semgrep, and stylelint rules and fetches semgrep
# through uvx on first use.
frontend-check: frontend-install
	cd $(FRONTEND_DIR) && $(BUN) run check:fmt && $(BUN) run lint && $(BUN) run check:types && $(BUN) run semantic

frontend-test: frontend-check
	cd $(FRONTEND_DIR) && $(BUN) run test && $(BUN) run test:a11y && $(BUN) run lint:ftl-vars

# The mockup's full verification chain: Tailwind compile check, lint,
# typecheck, unit + a11y + Fluent + semantic suites, the workspace
# Playwright spec (browsers must be installed), and moz-fluent-lint.
frontend-full: frontend-install
	cd $(FRONTEND_DIR) && $(BUN) run verify:full

# Daemon-free stub runtime: Bun mock API (HTTP + SSE + /api/features) plus a
# preview server for the built SPA on http://127.0.0.1:2020.
frontend-stub: frontend-install
	cd $(FRONTEND_DIR) && $(BUN) run dev

# `exec_code` resolves the helper beside the parent executable, so an install
# that omitted it would leave the tool unavailable. `MONTY_HELPER_CARGO`
# names the helper's `.cargo/config.toml`, so the recursion floor applies.
install-monty-helper:
	$(MONTY_HELPER_RELEASE_RUSTFLAGS) $(MONTY_HELPER_CARGO) install --path . --locked

install: install-monty-helper
	./scripts/build-wasm-extensions.sh
	$(RELEASE_RUSTFLAGS) $(CARGO_COMMAND) install --path .

install-with-overrides: install sync-local-wasm-overrides

sync-local-wasm-overrides:
	./scripts/sync-local-wasm-overrides.sh

build-github-tool-wasm:
	$(RELEASE_RUSTFLAGS) $(CARGO_COMMAND) build --manifest-path $(GITHUB_TOOL_MANIFEST) --release --target $(GITHUB_TOOL_WASM_TARGET)

# Format Rust and Markdown sources with the estate-wide formatter.
fmt:
	$(CARGO_COMMAND) fmt --all
	$(CARGO_COMMAND) fmt --manifest-path $(GITHUB_TOOL_MANIFEST) --all
	$(CARGO_COMMAND) fmt --manifest-path $(KANI_SMOKE_MANIFEST) --all
	$(CARGO_COMMAND) fmt --manifest-path $(MONTY_HELPER_MANIFEST) --all
	$(MDTABLEFIX) --in-place $(MDTABLEFIX_SELECT) $(MDTABLEFIX_RULES)
	$(MDLINT) --fix "**/*.md"

check-fmt:
	$(CARGO_COMMAND) fmt --all -- --check
	$(CARGO_COMMAND) fmt --manifest-path $(GITHUB_TOOL_MANIFEST) --all -- --check
	$(CARGO_COMMAND) fmt --manifest-path $(KANI_SMOKE_MANIFEST) --all -- --check
	$(CARGO_COMMAND) fmt --manifest-path $(MONTY_HELPER_MANIFEST) --all -- --check
	$(MDTABLEFIX) --check $(MDTABLEFIX_SELECT) $(MDTABLEFIX_RULES)

typecheck: check-build-tools
	$(CARGO_COMMAND) check --all --benches --tests --examples $(TEST_FEATURES)
	$(CARGO_COMMAND) check --all --benches --tests --examples --no-default-features --features libsql-test-helpers
	$(CARGO_COMMAND) check --all --benches --tests --examples --all-features $(TEST_FEATURES)
	$(CARGO_COMMAND) check --manifest-path $(GITHUB_TOOL_MANIFEST) --tests

lint: lint-clippy lint-whitaker yamllint actionlint

# Interrogate scans each target recursively, subject to its default exclusions.
INTERROGATE_VERSION ?= 1.7.0
INTERROGATE_TARGETS ?= tests scripts
# Level 2 prints a MISSED row per undocumented definition, which the
# `interrogate` recipe below looks for: the rounded percentage alone can pass a
# lone gap.
INTERROGATE_FLAGS ?= -vv --fail-under 100
# Cargo target directories (build output, generated stubs and the scratch crates
# of nested probes) are not owned by the repository. Interrogate 1.7.0 resolves
# each `--exclude` to an absolute path and skips a file when its path matches
# "<exclude>*" under fnmatch, where `*` also crosses `/`. A pattern must
# therefore end in `/*`: a bare `target` would also skip `target_utils.py`.
# `target/*` prunes the root directory and `*/target/*` a nested crate's.
# `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET_DIR` are excluded too, with the
# fnmatch metacharacters in their values escaped so that they match literally.
# Limitation: owned Python under a directory literally named `target` would be
# skipped by `*/target/*`, so the recipe fails if Git tracks any such file.
fnmatch_escape = $(subst ?,[?],$(subst *,[*],$(subst [,[[],$(1))))
INTERROGATE_EXCLUDES ?= --exclude 'target/*' --exclude '*/target/*' \
	$(if $(CARGO_TARGET_DIR),--exclude '$(call fnmatch_escape,$(CARGO_TARGET_DIR))/*') \
	$(if $(CARGO_BUILD_TARGET_DIR),--exclude '$(call fnmatch_escape,$(CARGO_BUILD_TARGET_DIR))/*')
INTERROGATE ?= $(UV_ENV) $(UV) tool run --python 3.14 --from 'interrogate==$(INTERROGATE_VERSION)' interrogate

# Interrogate rounds its percentage to one decimal, so `--fail-under 100` alone
# can pass a lone gap. This recipe also fails when `grep` finds a MISSED row in
# the report on standard output. `grep` reads the whole report (no `-q`), so an
# early exit cannot break the pipe under `pipefail`. CI runs this target in the
# code-style job, which sets up uv; the Rust lint jobs do not.
.PHONY: interrogate
interrogate: ## Enforce complete Python docstring coverage
	@owned="$$(git ls-files -- ':(glob)target/**/*.py' ':(glob)**/target/**/*.py' 2>/dev/null)"; \
	  if [ -n "$$owned" ]; then \
	    printf '%s\n' "interrogate: tracked Python under a target/ directory is excluded from the gate; move it:" "$$owned" >&2; \
	    exit 1; \
	  fi
	@report="$$($(INTERROGATE) $(INTERROGATE_FLAGS) $(INTERROGATE_EXCLUDES) $(INTERROGATE_TARGETS))"; \
	  status=$$?; \
	  printf '%s\n' "$$report"; \
	  test "$$status" -eq 0 || exit "$$status"; \
	  if printf '%s\n' "$$report" | grep '| *MISSED *|' >/dev/null; then \
	    printf '%s\n' 'interrogate: undocumented definitions remain; see the MISSED rows above' >&2; \
	    exit 1; \
	  fi

# `lint` runs the docstring gate; Make adds this prerequisite to the `lint`
# rule above.
lint: interrogate

lint-clippy: check-build-tools
	$(CARGO_COMMAND) clippy --all --benches --tests --examples $(TEST_FEATURES) -- -D warnings
	$(CARGO_COMMAND) clippy --all --benches --tests --examples --no-default-features --features libsql-test-helpers -- -D warnings
	$(CARGO_COMMAND) clippy --all --benches --tests --examples --all-features $(TEST_FEATURES) -- -D warnings
	$(CARGO_COMMAND) clippy --manifest-path $(GITHUB_TOOL_MANIFEST) --tests -- -D warnings
	# Name the package config so Cargo reads its recursion floor.
	$(MONTY_HELPER_CARGO) clippy --all-targets -- -D warnings

# Cover the TLS member's additional feature configuration with strict lints.
lint-libsql-transport: check-build-tools
	$(CARGO_COMMAND) clippy --target-dir $(call shell_quote,$(LIBSQL_TRANSPORT_TARGET_DIR)) --locked --package hyper-rustls@0.25.0 --all-targets --all-features -- -D warnings

# Whitaker runs under the toolchain its installer manages, not the repository's
# pin, so it takes none of the development standard. The literal `RUSTFLAGS`
# is the boundary: it displaces the `rustflags` tables, leaving out the
# parallel frontend and `mold`, and nothing else in the configuration reaches
# it. `RUSTFLAGS` is assigned to deny warnings, as the other gates do through
# Clippy's `-- -D warnings`.
lint-whitaker: check-build-tools
	RUSTFLAGS="-D warnings" $(WHITAKER) --all -- --workspace --all-targets --all-features
	RUSTFLAGS="-D warnings" $(WHITAKER) --all --manifest-path $(GITHUB_TOOL_MANIFEST) -- --tests

markdownlint: spelling
	MARKDOWNLINT_BASE="$(MARKDOWNLINT_BASE)" ./scripts/lint-changed-markdown.sh "$(BUNX)"

spelling:
	$(TYPOS_CONFIG_BUILDER) gate --repository . --scope all

nixie:
	$(NIXIE) --no-sandbox

audit: rust-audit

# Workspace members, including the TLS integration patch, share the root lockfile.
rust-audit:
	find . \
		\( -path '*/target/*' -o -path '*/node_modules/*' -o -path '*/.cache/*' -o -path '*/.venv/*' -o -path './.uv-cache/*' -o -path './.uv-tools/*' -o -path './crates/*' \) -prune -o \
		-name Cargo.toml -exec sh -c 'set -e; audit_command=$$1; shift; for manifest do \
			manifest_dir=$$(dirname "$$manifest"); \
			printf "Auditing Rust manifest %s\n" "$$manifest"; \
			if [ -f "$$manifest_dir/Cargo.lock" ]; then \
				python3 scripts/verify_audit_ignore_paths.py "$$manifest_dir/Cargo.lock"; \
				(cd "$$manifest_dir" && eval "$$audit_command" $(AUDIT_FLAGS) $(RUST_DECIMAL_AUDIT_FLAGS) $(LIBSQL_AUDIT_FLAGS) $(PDF_EXTRACT_AUDIT_FLAGS) $(RQUICKJS_AUDIT_FLAGS) $(EVENTSOURCE_AUDIT_FLAGS)); \
			else \
				(cd "$$manifest_dir" && eval "$$audit_command" $(AUDIT_FLAGS)); \
			fi; \
		done' sh $(call shell_quote,$(value CARGO_AUDIT_COMMAND)) {} +
	# The Monty helper is out of workspace and owns its lockfile, so the
	# recursive scan above prunes it with the other `crates/` entries. It is
	# audited here, when it is present, under its own lockfile's ignores.
	@if [ -f $(MONTY_HELPER_MANIFEST) ]; then \
		cd $(MONTY_HELPER_DIR) && \
		printf 'Auditing Rust manifest %s\n' '$(MONTY_HELPER_MANIFEST)' && \
		python3 ../../scripts/verify_audit_ignore_paths.py Cargo.lock && \
		$(CARGO_AUDIT_COMMAND) $(AUDIT_FLAGS); \
	fi

# The whole suite, for a developer. CI runs the workspace, GitHub tool, and
# libSQL TLS suites on separate lanes.
test: test-workspace test-github-tool test-libsql-transport

# Set when the nextest profile runs trybuild, which `default` and `coverage`
# leave out. Those runs need no nested preparation.
NESTED_PROFILE = $(filter-out default coverage,$(NEXTEST_PROFILE))
MATRIX_NO_DEFAULT_FEATURES = --no-default-features --features libsql-test-helpers
MATRIX_ALL_FEATURES = --features postgres,libsql-test-helpers,html-to-markdown,embedded-postgres

# The workspace suite alone. `tools-src/github` is excluded from the workspace,
# so `--workspace` does not reach it; the WASM build is needed by schema tests.
test-workspace: check-build-tools
	$(MAKE) build-github-tool-wasm
	$(if $(NESTED_PROFILE),$(MAKE) prepare-nested-tests)
	$(MAKE) prepare-wasm-cache
	$(NEXTEST) run --workspace $(TEST_FEATURES) --profile $(NEXTEST_PROFILE)

# trybuild's generated project compiles the whole dependency tree on a cold
# target directory. Build it before nextest starts any per-test timer, with the
# same features as the run that follows, so nothing compiles twice.
prepare-nested-tests: check-build-tools
	$(CARGO_COMMAND) test --workspace $(TEST_FEATURES) --test trybuild -- --exact a_nested_fixture_preparation

# Compile the dev WASM tools into wasmtime's on-disk cache before any timed
# test loads them. `test-workspace` runs it after its own preflight.
.PHONY: prepare-wasm-cache
prepare-wasm-cache:
	$(CARGO_COMMAND) test --workspace $(TEST_FEATURES) --test e2e_traces -- --exact wasm_cache_preparation::a_dev_wasm_cache_preparation

# What `coverage.yml` compiles on main for the Tests lane. It builds the test
# binaries and the nested project and runs no other test.
warm-test-cache: check-build-tools
	$(NEXTEST) run --workspace $(TEST_FEATURES) --profile $(NEXTEST_PROFILE) --no-run
	$(MAKE) prepare-nested-tests

# The GitHub tool crate's own suite is outside the workspace, so CI gives it a
# separate lane rather than repeating it in each workspace matrix leg.
test-github-tool: check-build-tools
	$(CARGO_COMMAND) test --manifest-path $(GITHUB_TOOL_MANIFEST)

test-cargo: check-build-tools
	$(MAKE) build-github-tool-wasm
	$(CARGO_COMMAND) test $(TEST_FEATURES)
	$(CARGO_COMMAND) test --manifest-path $(GITHUB_TOOL_MANIFEST)

test-matrix: check-build-tools
	$(MAKE) build-github-tool-wasm
	$(MAKE) prepare-wasm-cache
	$(if $(NESTED_PROFILE),$(MAKE) prepare-nested-tests TEST_FEATURES="$(TEST_FEATURES)")
	$(NEXTEST) run --workspace $(TEST_FEATURES) --profile $(NEXTEST_PROFILE)
	$(if $(NESTED_PROFILE),$(MAKE) prepare-nested-tests TEST_FEATURES="$(MATRIX_NO_DEFAULT_FEATURES)")
	$(NEXTEST) run --workspace $(MATRIX_NO_DEFAULT_FEATURES) --profile $(NEXTEST_PROFILE)
	$(if $(NESTED_PROFILE),$(MAKE) prepare-nested-tests TEST_FEATURES="$(MATRIX_ALL_FEATURES)")
	$(NEXTEST) run --workspace $(MATRIX_ALL_FEATURES) --profile $(NEXTEST_PROFILE)
	$(CARGO_COMMAND) test --manifest-path $(GITHUB_TOOL_MANIFEST) -- --nocapture

test-matrix-cargo: check-build-tools
	$(MAKE) build-github-tool-wasm
	$(CARGO_COMMAND) test $(TEST_FEATURES) -- --nocapture
	$(CARGO_COMMAND) test --no-default-features --features libsql-test-helpers -- --nocapture
	$(CARGO_COMMAND) test --features postgres,libsql-test-helpers,html-to-markdown,embedded-postgres -- --nocapture
	$(CARGO_COMMAND) test --manifest-path $(GITHUB_TOOL_MANIFEST) -- --nocapture

# Validate the mutation-testing caller workflow contract.
test-workflow-contracts:
	$(CV005_CONTRACTS) check --repository .
	uv run --python '>=3.12' --with 'pytest>=8' --with 'pyyaml>=6' --with 'hypothesis>=6' --with 'pytest-xdist==3.8.0' pytest tests/workflow_contracts -q -n auto

test-monty-helper: check-build-tools
	$(MONTY_HELPER_CARGO) nextest run -p axinite-monty-helper --profile $(NEXTEST_PROFILE)

# The executable `exec_code` launches, built from the helper package.
MONTY_HELPER_BIN := $(abspath $(CURDIR)/$(MONTY_HELPER_DIR)/target/debug/axinite-monty-helper)

# Real-process tests for `exec_code`. The tests take the helper's absolute path
# from `AXINITE_MONTY_HELPER`; nothing is discovered from PATH or from the test
# runner's own directory. Building the helper first keeps them hermetic.
test-monty-e2e: check-build-tools
	$(MONTY_HELPER_CARGO) build -p axinite-monty-helper
	AXINITE_MONTY_HELPER=$(MONTY_HELPER_BIN) $(NEXTEST) run -p axinite \
		-E 'binary(monty_helper_e2e) | binary(monty_helper_limits) | binary(monty_supervisor_protocol)' \
		$(TEST_FEATURES) --profile $(NEXTEST_PROFILE)

# Release acceptance stages the parent and helper together in a directory that
# is not the development build tree, then exercises that installation with no
# `AXINITE_MONTY_HELPER` in the environment. The staged parent itself runs
# `doctor`, whose Monty check resolves the helper beside itself and completes
# one round trip; the test binaries are copied in afterwards so the
# real-process suite also runs from the staged directory.
MONTY_RELEASE_STAGE := $(abspath $(CURDIR)/target/monty-release)
MONTY_RELEASE_BIN := $(MONTY_RELEASE_STAGE)/bin
MONTY_RELEASE_TESTS := monty_helper_e2e monty_helper_limits monty_supervisor_protocol

release-monty: check-build-tools
	$(CARGO_COMMAND) build --release --bin axinite
	$(MONTY_HELPER_RELEASE_RUSTFLAGS) $(MONTY_HELPER_CARGO) build --release -p axinite-monty-helper
	rm -rf $(MONTY_RELEASE_BIN)
	mkdir -p $(MONTY_RELEASE_BIN)
	cp $(CURDIR)/target/release/axinite $(MONTY_RELEASE_BIN)/
	cp $(CURDIR)/$(MONTY_HELPER_DIR)/target/release/axinite-monty-helper $(MONTY_RELEASE_BIN)/

# Every stage here fails the target on its own: the compiler's message stream
# is written to a file so a `jq` failure is not lost at the end of a pipeline, the copy
# count is checked against the expected three, and a run loop that finds no
# binary is an error rather than a silent pass. The binaries run single-
# threaded because the helper's admission pool is process-wide: libtest's
# default parallelism would have several tests competing for four permits.
test-monty-release: release-monty
	test -x $(MONTY_RELEASE_BIN)/axinite
	test -x $(MONTY_RELEASE_BIN)/axinite-monty-helper
	@set -e; \
	$(CARGO_COMMAND) test -p axinite $(TEST_FEATURES) --no-run --message-format=json \
		$(foreach test,$(MONTY_RELEASE_TESTS),--test $(test)) \
		> $(MONTY_RELEASE_STAGE)/cargo-messages.json; \
	jq -r 'select(.executable != null and (.target.kind | index("test"))) | .executable' \
		$(MONTY_RELEASE_STAGE)/cargo-messages.json > $(MONTY_RELEASE_STAGE)/test-binaries.txt; \
	while read -r exe; do cp "$$exe" $(MONTY_RELEASE_BIN)/; done \
		< $(MONTY_RELEASE_STAGE)/test-binaries.txt; \
	copied=$$(find $(MONTY_RELEASE_BIN) -maxdepth 1 -type f -perm -u+x \
		-name 'monty_*' | wc -l); \
	expected=$(words $(MONTY_RELEASE_TESTS)); \
	test "$$copied" -eq "$$expected" \
		|| { echo "staged $$copied test binaries, expected $$expected" >&2; exit 1; }; \
	env -u AXINITE_MONTY_HELPER $(MONTY_RELEASE_BIN)/axinite --no-db doctor \
		> $(MONTY_RELEASE_STAGE)/doctor.log 2>&1 || true; \
	grep -q '\[pass\] Monty helper' $(MONTY_RELEASE_STAGE)/doctor.log \
		|| { echo "the staged parent could not run the helper it ships with:" >&2; \
		     cat $(MONTY_RELEASE_STAGE)/doctor.log >&2; exit 1; }; \
	for exe in $(MONTY_RELEASE_BIN)/monty_*; do \
		echo "running $$exe"; \
		env -u AXINITE_MONTY_HELPER "$$exe" --test-threads 1; \
	done

# The behaviour tests use the same feature set as the workspace suite so they
# reuse its build graph instead of compiling a second one.
test-monty-bdd: check-build-tools
	$(NEXTEST) run -p axinite --test monty_exec_code_bdd $(TEST_FEATURES) --profile $(NEXTEST_PROFILE)

# Unsafe-boundary verification (docs/adrs/adr-0015-audited-unsafe-boundaries.md).
#
# `boundary-contract` checks the crate allow-list and proves, with the
# compiler, that every safe crate rejects unsafe code. It builds three small
# crates in a scratch workspace under `target/`.
#
# `miri` interprets the host-runnable boundary and memory paths under a pinned
# dated nightly. The `miri` component is installed by the dedicated CI job
# only (`rustup component add miri --toolchain $(MIRI_TOOLCHAIN)` locally).
# The pin is the nightly `rust-toolchain.toml` names. Isolation is
# disabled so Miri forwards file-system calls; tests that need syscalls Miri
# cannot model carry `#[cfg_attr(miri, ignore = "...")]` and are listed in
# docs/rust-boundary-verification.md.
#
# The generated WebAssembly glue is written for a 32-bit target, and two facts
# follow. It lays out the return area for 4-byte pointers, so on a 64-bit host
# it under-aligns it (Miri reports "alignment 4, but alignment 8 is required"),
# and the ABI round trips therefore run for `$(MIRI_ABI_TARGET)`, which has
# WebAssembly's pointer width. And it lowers a string by taking `as_ptr()` of
# an owned boxed slice, forgetting the box, and later freeing through that
# pointer, which both of Miri's aliasing models reject (wit-bindgen 0.36, 0.41
# and 0.51 all emit it). So the round trips in `MIRI_ABI_ROOTS` run with
# Stacked Borrows off, and everything else, the guest logic included, runs
# with it on. Allocation, bounds, alignment, initialization and leak checks
# stay on for the round trips.
MIRI_TOOLCHAIN ?= $(shell awk -F'"' '/^[[:space:]]*channel[[:space:]]*=/ { print $$2; exit }' $(RUST_TOOLCHAIN_FILE))
MIRIFLAGS ?= -Zmiri-disable-isolation
MIRI_ABI_TARGET ?= i686-unknown-linux-gnu
# Standalone WASM component roots that carry host-runnable unit tests.
MIRI_COMPONENT_ROOTS := channels-src/discord channels-src/slack \
	channels-src/telegram channels-src/whatsapp tools-src/github \
	tools-src/telegram tools-src/web-search
# The subset with ABI round trips in the `src/bindings/abi_round_trip*` modules.
MIRI_ABI_ROOTS := channels-src/discord tools-src/web-search
MIRI_CARGO = MIRIFLAGS="$(MIRIFLAGS)$(1)" $(CARGO_COMMAND) +$(MIRI_TOOLCHAIN) miri test

.PHONY: boundary-contract miri print-miri-toolchain
boundary-contract: check-build-tools
	python3 scripts/check_unsafe_boundaries.py

print-miri-toolchain:
	@printf '%s\n' '$(MIRI_TOOLCHAIN)'

miri: check-build-tools
	$(call MIRI_CARGO,) --package ambient-fs
	@for root in $(MIRI_COMPONENT_ROOTS); do \
		echo "== miri: $$root (guest logic)"; \
		$(call MIRI_CARGO,) --manifest-path "$$root/Cargo.toml" \
			-- --skip abi_round_trip || exit 1; \
	done
	@for root in $(MIRI_ABI_ROOTS); do \
		echo "== miri: $$root (ABI round trips, $(MIRI_ABI_TARGET), Stacked Borrows off)"; \
		$(call MIRI_CARGO, -Zmiri-disable-stacked-borrows) \
			--target $(MIRI_ABI_TARGET) --manifest-path "$$root/Cargo.toml" \
			-- abi_round_trip || exit 1; \
	done

clean:
	$(CARGO_COMMAND) clean
	$(CARGO_COMMAND) clean --manifest-path $(GITHUB_TOOL_MANIFEST)
	rm -rf $(WASM_SHARED_TARGET_DIR)

# Exercise the TLS member with HTTP/2 enabled as well as the SDK default HTTP/1 path.
test-libsql-transport: check-build-tools
	$(CARGO_COMMAND) test --target-dir $(call shell_quote,$(LIBSQL_TRANSPORT_TARGET_DIR)) --locked --package hyper-rustls@0.25.0 --all-features --lib --examples
	$(CARGO_COMMAND) test --target-dir $(call shell_quote,$(LIBSQL_TRANSPORT_TARGET_DIR)) --locked --package hyper-rustls@0.25.0 --all-features --doc
	$(CARGO_COMMAND) test --target-dir $(call shell_quote,$(LIBSQL_TRANSPORT_TARGET_DIR)) --locked --package hyper-rustls@0.25.0 --doc
	$(CARGO_COMMAND) test --target-dir $(call shell_quote,$(LIBSQL_TRANSPORT_TARGET_DIR)) --locked --package hyper-rustls@0.25.0 --no-default-features --features rustls-native-certs,tokio-runtime,http1 --doc

YAMLLINT ?= yamllint
ACTIONLINT ?= actionlint

# yamllint reads `.yamllint.yml`, which extends `.yamllint-estate.yml`, and
# resolves that path against the working directory, so it runs from the root.
.PHONY: yamllint actionlint
yamllint: ## Lint every tracked YAML file strictly
	git ls-files --cached -- '*.yml' '*.yaml' >/dev/null
	git ls-files -z '*.yml' '*.yaml' | xargs -0 -r $(YAMLLINT) --strict --

actionlint: ## Lint the GitHub Actions workflows, including their shell scripts
	$(ACTIONLINT)
