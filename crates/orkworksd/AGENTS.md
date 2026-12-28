# Rust Sidecar Instructions

Read the root [`AGENTS.md`](../../AGENTS.md) first. These instructions apply before changing anything under `crates/orkworksd/`.

## Validation

For Rust implementation changes, run these commands from the repository root.
Docs-only edits use the root guide's documentation checks:

```bash
cargo build --locked --manifest-path crates/orkworksd/Cargo.toml
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml
cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check
```

The full Rust suite also requires Node from the repository `.nvmrc` and a frozen
desktop dependency install (`pnpm --dir apps/desktop install --frozen-lockfile`).
The signed knowledge route tests invoke the real Electron TypeScript transport and
knowledge updater/cache against the authenticated sidecar router. `fs-ext` must
use the host Node ABI: do not run the Electron native rebuild before these tests.
CI's full Linux Rust jobs provision Node and install these dependencies first.

The desktop package can also build the sidecar with `cd apps/desktop && pnpm build:rust`.

### Formatting footgun

`cargo fmt -- <files>` run from the repository root forwards the arguments differently than expected and formats the **entire crate**, silently reformatting untouched files. To format specific files, either run from inside `crates/orkworksd/` or invoke rustfmt directly:

```bash
cd crates/orkworksd && cargo fmt -- src/foo.rs
rustfmt --edition 2021 crates/orkworksd/src/foo.rs
```

PR CI runs `cargo fmt --check` as a blocking gate, so format before committing.

## Module layout

- `metadata.rs` — `SessionMetadata` and the on-disk metadata store, the source of truth for session state.
- `metadata/session_storage.rs` — the per-workspace JSON-or-SQL choice and the only route to the legacy `sessions/` and `session-state/` directories. Obtain record paths through it, including descriptor-based access.
- `session_store.rs` and `session_store/` — ordinary SQLite adapter, enabled by `sqlite-activation` in development and the owner's macOS arm64 and Windows x64 personal builds. Signed releases still have the feature off. Switching a real workspace requires separate owner approval under the [rollout plan](../../docs/superpowers/plans/2026-12-22-sqlite-activation.md#10-roll-out).
- `session_store/legacy_drift.rs` — compares the JSON files from before the switch with the import manifest, one entry at a time, after opening and for `inspect`.
- `session_store/maintenance.rs` — the owner's offline `workspace-storage` command (inspect, switch, recover, backup, restore), compiled only with `sqlite-activation`. It runs before any router or runtime and must keep needing words typed by a person.
- `held_dir.rs` — file operations relative to a directory that stays open, for Unix and Windows x64. Use it instead of new `openat` or `NtCreateFile` calls.
- `session_types.rs`, `session_view.rs` — session-facing types and pure view helpers; `session_projection.rs` owns the stateful session-listing projection and its write-back policy.
- `harness.rs` and its `definition`, `registry`, and `store` submodules — versioned harness definitions, sparse overrides, resolved immutable capability snapshots, and persistence.
- `providers.rs` — model provider registry, fallback, and capacity state.
- `peon.rs` — terminal-output observation and label/status inference.
- `git.rs`, `migration.rs`, `workspace_runtime.rs` — Git context detection, on-disk migrations, and workspace bootstrap.
- `http/` — thin HTTP handler submodules (session, harness, provider, retention, and attention hook) delegating to `AppState`.
- `runtime/` — background tasks: terminal/PTY runtime (`SessionRuntime`, PTY lifecycle), Peon observation loop, and retention cleanup.
- `main.rs` — Axum router and the `AppState`/`SessionHandle` definitions and startup.

## Protocol and architecture references

The scoped [metadata-protocol constraints](../../docs/agents/runtime-contracts.md#metadata-protocol) remain authoritative, including provenance, retention, detached runtime, and explicit-approval rules. Read the relevant sections of [`docs/agents/architecture.md`](../../docs/agents/architecture.md) for inter-component flow and [`docs/agents/domain-entities.md`](../../docs/agents/domain-entities.md) before changing `SessionMetadata`, session status/lifecycle vocabulary, or related session/API mappings.

For cross-component work, also read [`apps/desktop/AGENTS.md`](../../apps/desktop/AGENTS.md).
