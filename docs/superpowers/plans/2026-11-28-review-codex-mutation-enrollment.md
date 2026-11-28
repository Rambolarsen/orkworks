---
type: Qualification Plan
title: Qualify controlled mutation coverage and shared capture-epoch enrollment
description: Six-surface caller audit, zero-inversion lock-order proof, and bounded dormant enrollment plan for Stage 2 of Codex capture qualification.
tags: [orkworks, review, codex, capture, mutation, qualification]
status: stable
workflow_status: completed
---

# Qualify controlled mutation coverage and shared capture-epoch enrollment

Outcome: complete Stage 2 of
[the capture qualification roadmap](2026-11-22-review-codex-capture-qualification.md)
by proving exhaustive caller coverage, one zero-inversion lock order, and a
dormant process-local `ConfigurationCaptureOwner` with checked `u64` epoch
enrollment across every controlled mutation lane, without altering manual flows
or activating Stage 3 capture publication. Track
[#2317](https://github.com/Rambolarsen/orkworks/issues/2317) under
[#1899](https://github.com/Rambolarsen/orkworks/issues/1899),
[#1966](https://github.com/Rambolarsen/orkworks/issues/1966),
[#1972](https://github.com/Rambolarsen/orkworks/issues/1972), and closed Stage 1
gates [#1981](https://github.com/Rambolarsen/orkworks/issues/1981) and
[#2304](https://github.com/Rambolarsen/orkworks/issues/2304).

Authoritative contracts:
- [Complete Codex capture inventory and custody](../specs/2026-11-22-review-codex-capture-design.md) (`One shared checked owner`)
- [Ordinary-review catalog and integration leaves](../specs/2026-11-20-review-configuration-leaves-design.md)
- [Qualify the first Codex capture inventory and custody](2026-11-22-review-codex-capture-qualification.md) (Stage 2)
- [Qualify the fixed five-resource Codex physical observer](2026-11-28-review-codex-five-resource-observer.md) (Stage 1 complete on macOS 26.6.2 arm64)

Pass condition: a dormant `ConfigurationCaptureOwner` on `AppState` enrolls
every audited controlled writer before its first observable effect under one
proven leaf-lock ordering with zero lock inversion, preserves identical manual
behavior across all existing tests, and passes deterministic fault-injection
tests covering failure before/after publication, writer-drain, repeated
identical bytes, observed `A -> B -> A`, owner/workspace/native-evidence
replacement, panic-drop uncertainty, and checked `u64` epoch exhaustion.

## Non-goals and preserved gates

- No Stage 3 dormant capture producer, typed catalog/workspace/readiness/context/native
  join, or preview publication.
- No production custody-pool bootstrap activation, physical admission, or
  prepared `Start`.
- No broad refactor of manual `HarnessStore`, `workspace_memory`, integration,
  or hook-observation flows merely to simplify enrollment.
- No edits to frozen `crates/orkworksd/build.rs`.
- No cross-process file lock added to `~/.orkworks/hook-scripts/` or manual
  launch mutexes; external mutations remain detected by Stage 1's physical
  observer and fresh revalidation.

## Six-surface caller audit (`origin/main` `8595717b`)

Every production writer, startup/recovery seam, and owner-replacement path
under `crates/orkworksd/src/` was audited against `8595717b`:

| Surface | Production Callers (`crates/orkworksd/src/`) | Existing Lane / Lock Order | First Observable Effect | Partial-Failure / Uncertainty Window | Enrollment Decision |
| --- | --- | --- | --- | --- | --- |
| 1. `HarnessStore` & `harness_catalog` | `http/harness_handlers.rs`: `create_harness` (`:101`), `update_harness` (`:169`), `delete_harness_at` (`:281`), `remove_harness_profile` (`:433`) -> `HarnessStore::mutate_at` (`harness/store.rs:255`). Startup: `main.rs:308` -> `load_for_startup`. | `projection_lock -> [workspace.lock() dropped in delete] -> write_lock -> document_lock -> harness_catalog.write()`; post-lock `bump_harness_probe_generation()` and `providers.reconcile_harness_provider_settings()`. | `document_lock` creates `harnesses.json.lock`, then `FileAtomicWriter::replace_if_revision` replaces `harnesses.json`, then `*catalog.write() = registry`. | Disk `harnesses.json` replaces **before** `*catalog.write() = registry` (`:285-296`). Startup `load_for_startup` (`Err`) publishes builtins-only while invalid file stays on disk. | Acquire `MutationToken` **inside** each handler's `spawn_blocking` closure before `projection_lock` and resolve it before returning (preventing HTTP cancellation from releasing `in_flight_writers` while `spawn_blocking` writes and avoiding overlap with `reconcile_unreferenced.await`); `abort_before_effect` on pre-write `RevisionChanged`/`Mutation`/`Validation`; `mark_uncertain` on `replace_if_revision` I/O failure or panic before catalog swap. Initialize owner `uncertain = true` if `load_for_startup` returned `Some(error)`. |
| 1b. Read-only `with_locked_snapshot` callers | `taskmaster/provider_catalog.rs:51`, `taskmaster/inference_approval.rs:44-169`, `taskmaster/runtime/inference.rs:94-724`. | `write_lock -> document_lock -> [PersistenceGuard -> data.lock() -> workspace.lock()]` (never holds `projection_lock`). | Read-only for `harnesses.json`/`harness_catalog` (creates `.lock` file only). | Never mutates the 5 resources, `harnesses.json`, `workspace.json`, or `codex-hook-observation.json`. | **Do not enroll** and never acquire `ConfigurationCaptureOwner::fence` inside `with_locked_snapshot` (preserves zero inversion with `taskmaster`'s `write_lock -> workspace.lock()` order). |
| 2. Workspace active selection & `workspace.json` | `session_application.rs`: `set_active_harnesses_at` (`:5170`), `open_workspace_inner` (`:3622`), `set_active_session` (`:5127`), `forget_session` (`:5314` -> `delete_session_evidence` -> `clear_last_active_session_if_matches`); `runtime/retention.rs`: `retention_cleanup_once_with_close_wait` (`:361`, Stage 2 `:613-700` -> `delete_session_evidence` -> `clear_last_active_session_if_matches`); `session_application/sql_writes/deletion.rs:318-395` (`CapturedDeletion::remove` -> `BoundSettingsCleanup::clear` in `metadata/workspace_memory/sql_cleanup.rs:42`). | `set_active_harnesses_at`: `projection_lock -> transition_lock -> workspace.lock() -> Owner::edit() -> harness_catalog.read() -> sessions.lock() -> prompt_authority::registry() -> session_write_locks`. `open_workspace_inner`: `projection_lock -> workspace.lock() -> WorkspaceLease -> Owner::edit() -> harness_catalog.write() -> providers -> workspace.lock() -> sessions.lock()`. `set_active_session`: `workspace.lock() -> Owner::edit()`. `forget_session` / `retention` Stage 2: `[retention_config.read().await dropped before lock] -> projection_lock -> workspace.lock() -> [CleanupNamespace] -> sessions/organization -> Owner::edit()`. `CapturedDeletion::remove`: `lane.lock_owned() -> reservation -> Owner::edit()`. | `set_active_harnesses_at`: revokes `prompt_authority` + clears session tuples (`:5244`) **before** `edit.write(&memory)` (`:5266`). `open_workspace_inner`: swaps `harness_catalog` (`:3713`) and normalizes `workspace.json` (`:3745`) **before** `workspace.replace` (`:3819`), followed by `recover_orphaned_executions` (`:3868`). `forget_session`/`retention`/`CapturedDeletion`: rewrites `workspace.json` via `Owner::edit()`. | Partial mutation if `edit.write` fails after revocation, or `clear_prompt_authority_tuple` fails (`revocation_persistence_failed` returning `Err(Internal)` at `:5275` after revocation + `workspace.json` write), or `open_workspace_inner` fails between `:3713` and `:3875`, or `fsync(&directory)` fails after `renameat` in `BoundSettingsCleanup`. | Enroll `MutationToken` at Level 0 in **all six** `workspace.json` writers: before `projection_lock` in `set_active_harnesses_at`, `open_workspace_inner`, `forget_session`, and `retention_cleanup_once_with_close_wait` (after dropping `retention_config.read().await` in the `delete_archived_after_days > 0` branch); before `workspace.lock()` in `set_active_session`; and at the top of `CapturedDeletion::remove`'s `spawn_blocking` closure (for `Stage::Settings`) **before** `lane.lock_owned()`. Mark `uncertain` on any failure after first side effect (including `revocation_persistence_failed` and post-`renameat` errors, and post-adoption `recover_orphaned_executions` while still bumping `workspace_generation`). |
| 3 & 4. Codex `OwnedAction`, all integration mutations, and all `~/.orkworks/hook-scripts/*` writers | `harness_integration_application.rs`: `mutate_harness` (`:287`), `mutate_group` (`:454`), `reconcile_unreferenced` (`:757`, called from `delete_harness_at`, `remove_harness_profile`, and `http/session_handlers.rs:241` `set_workspace_inner`) -> `OwnedAction` (`harness_integration_codex.rs:106`) for Codex; `JsonHookHandler`/`OpenCodeHandler`/`AiderHandler` for non-Codex. Single production writer to `~/.orkworks/hook-scripts/*`: `ReporterAssetResolver::reconcile` (`harness/integration.rs:764`) called by Codex, OpenCode (`session-metadata.py`), Claude/Gemini/Copilot/Antigravity (`report-harness-event.sh`). | Phase 1 (async, read-only): `resolve_tool_gate(...).await`. Phase 2: `projection_lock -> harness_catalog.read() -> workspace.lock()`. Codex captures `WorkspaceLease` + `IntegrationClaim`, drops app locks, runs on `spawn_blocking`. Non-Codex runs synchronously inside `projection_lock -> workspace.lock()`. | `Install`/`Repair`: `reconcile` writes `~/.orkworks/hook-scripts/*` + `chmod +x`, then `ConfigFileTransaction::commit` writes workspace target (`.codex/hooks.json`), then Codex calls `clear_codex_hook_observation()`. `Uninstall`/`Cleanup`: commits target then clears observation. | Non-Codex installs also write `~/.orkworks/hook-scripts/*` (`session-metadata.py`, `report-harness-event.sh`) outside Codex's `IntegrationClaim`. Partial failure between `hook-scripts/*`, `.codex/hooks.json`, and `clear_codex_hook_observation()` leaves disk diverged. | Acquire `MutationToken` in **all** integration mutations (Codex **and** non-Codex) **after** `resolve_tool_gate(...).await` and **right before** `projection_lock` (so async probe cancellation never falsely latches `uncertain`; pre-effect rejections `UnknownHarness`/`NoWorkspace`/`DefinitionChanged`/`WorkspaceChanged`/`RevisionConflict`/`OwnedAction::capture` `RevisionChanged` call `abort_before_effect`). Move the token into `OwnedAction` as its **last** struct field (dropped after `_lease` and `_claim`), and in `OwnedAction::run(self)` explicitly drop `_claim` and `_lease` before resolving the token; fail-close post-`reconcile`/post-`commit` errors and `spawn_blocking` join/panic errors as `mark_uncertain`. |
| 5. Hook-observation writes & clears (`codex-hook-observation.json`) | 1. `session_application/hook_observation.rs:155` (`record_codex_hook_observation` via HTTP `/harness-session` and JSON `CodexHookReportRelay`). 2. `session_application/sql_writes/native/trust.rs:5` (`finish_identity_observation` via SQL `CodexHookReportRelay`). 3. `Store::clear` via `OwnedAction` (covered by Surface 3). (`MetadataStore::{write,clear}_codex_hook_observation` are test-only; `report_attention` only reads/validates.) | `projection_lock -> [transition_lock.try_lock()] -> workspace.lock() -> sessions.lock() -> Stamp::try_claim()` (`hook_observation::Store::state`), drops app locks, `spawn_blocking` holds `_lease` + `Claim` (`busy = true`) -> `write_atomic`. | `create_dir_all` + `write_atomic` on `<metadata_root>/codex-hook-observation.json`. | Identity report already committed before observation file write; `Claim::write` I/O failure or `spawn_blocking` panic leaves observation file unupdated or uncertain. | Enroll `MutationToken` before `projection_lock` in both `record_codex_hook_observation` and `finish_identity_observation`; inside `spawn_blocking`, bind `token` as the **first** local `let` binding (so reverse local drop order drops `claim` and `_lease` first, and resolve `token` explicitly after dropping `claim` and `_lease`; `abort_before_effect` if `Busy`/`Obsolete`/stale before `spawn_blocking`; `commit_clean` on `Ok(())`; `mark_uncertain` / default-Drop on I/O failure or panic). |
| 6. Owner / build / home / workspace / native-evidence replacement | `AppState` startup (`main.rs:308-355`), `open_workspace_inner` (`:3819`, `:3832`), `AppState::bump_harness_probe_generation` (`:245`), dynamic `dirs::home_dir()` / `scripts_source_dir()` calls (`harness_integration_application.rs:878-899`). | `AppState::workspace` swap under `projection_lock -> workspace.lock()`; `VersionProbeCache::bump_generation()` (`AtomicU64::fetch_add(SeqCst)`). | New `WorkspaceState` + fresh `Arc<hook_observation::Store>` (even on same-path reopen!); probe cache generation bump. | `HarnessStore` freezes `HOME` at startup while `ReporterAssetResolver` resolves `HOME` and `scripts_source_dir()` dynamically per call; `open_workspace_inner:3832` calls `bump_harness_probe_generation()` **while holding `projection_lock` and `workspace.lock()`**. | Pin startup `StartupEnvironmentIdentity { home_dir, scripts_source_dir, build_identity }` on `ConfigurationCaptureOwner` (using `codex_capture_owner::build_identity()` on macOS and an equivalent cross-platform compile-time SHA-256 over package/target/scripts on non-macOS, keeping `build.rs` untouched); keep lock-free `bump_harness_probe_generation()` calling `invalidate_external_evidence()` only outside legacy locks, while `open_workspace_inner:3832` calls `integration_probe_cache.bump_generation()` directly inside its lock (covered by `open_workspace_inner`'s Level-0 `MutationToken`) so `fence` is **never** acquired while holding `projection_lock` or `workspace.lock()`. Provide `new_replacement()` creating a fresh `UUIDv4` instance. |

Read-only inspection paths (`list_harnesses`, `duplicate_harness`, `inspect_harness`, `inspect_group`, `list_workspace`, `report_attention`) are verified non-mutating for the Codex 5-resource, `harnesses.json`, `workspace.json`, and `codex-hook-observation.json` surfaces. (`inspect_*` for `claude-code`/`copilot` may revoke prompt authority for those harnesses only, never mutating Codex capture inputs; Stage 3 will never call `inspect_*` as capture.)

## Lock-order and zero-inversion proof

All existing locks form a DAG with two entry roots:
- **Root A (`AppState::projection_lock`):**
  `projection_lock` -> `transition_lock` -> `workspace.lock()` -> `workspace_memory::Owner::edit` (nonblocking CAS) -> `harness_catalog` -> `sessions.lock()` -> `prompt_authority::registry` -> `session_write_locks` / `hook_observation::Store::state` (nonblocking `try_claim`/`try_integration`).
  In `harness_handlers.rs`: `projection_lock` -> `HarnessStore::write_lock` -> `document_lock` -> `harness_catalog.write()`.
- **Root B (`TaskmasterRuntime` read-only `with_locked_snapshot`):**
  `HarnessStore::write_lock` -> `document_lock` -> `PersistenceGuard` -> `TaskmasterRuntime::data` -> `workspace.lock()`.

`ConfigurationCaptureOwner::fence` (`Mutex<CaptureOwnerState>`) adds **zero deadlock risk** by enforcing two simultaneous invariants:

1. **Strict Leaf-Lock Property (Out-Degree 0):** While `fence` is held, code **only** reads or mutates plain in-memory fields (`epoch: u64`, `in_flight_writers: usize`, `uncertain: bool`, `exhausted: bool`, `last_uncertain_reason: Option<UncertaintyReason>`, `workspace_generation: u64`). It **never** calls a closure, performs I/O, awaits, blocks on a `Condvar`, or acquires any other lock. A lock with out-degree `0` cannot participate in any wait cycle.
2. **Strict Level-0 RAII Bracketing (Respecting Rust Drop Order):** Every enrolled
   writer acquires its `MutationToken` **before** acquiring any legacy lock
   (`projection_lock`, `workspace.lock()`, `HarnessStore::write_lock`,
   `lane.lock_owned()`, `Owner::edit()`, `hook_observation::Store::state`),
   immediately releasing `fence` before entering the legacy lane. No caller ever
   acquires `fence` while holding a legacy lock. Because Rust drops **local `let`
   bindings in reverse declaration order** but drops **struct fields in
   top-to-bottom declaration order**:
   - In synchronous blocks and `spawn_blocking` closures, declare `let token = ...;`
     as the **first** local binding (and explicitly drop legacy guards / `Claim` /
     `_lease` before resolving `token`).
   - In `OwnedAction`, declare `token: MutationToken` as the **last** struct
     field (after `_lease` and `_claim`), and in `OwnedAction::run(self)`
     destructure `self`, explicitly drop `_claim` and `_lease`, and then resolve
     `token`.
3. **Nonblocking Capture / Publication:** Future Stage 3 capture snapshots `(owner_id, epoch, workspace_generation, startup_env)` under `fence` and returns `Unavailable` immediately if `in_flight_writers > 0 || uncertain || exhausted`; it never waits for writers and never acquires legacy writer lanes under `fence`.

## `ConfigurationCaptureOwner` state machine and module layout

Add one dormant cross-platform module
`crates/orkworksd/src/taskmaster/configuration_capture_owner.rs` (wired as
`capture_owner: Arc<ConfigurationCaptureOwner>` on `AppState`, with no Stage 3
producer or HTTP surface):

- **Identity & state (under `fence: Mutex<CaptureOwnerState>`):**
  - `owner_id: uuid::Uuid` (fresh `UUIDv4` per owner instance; never recycled on replacement)
  - `epoch: u64` (starts at `1`; every enrollment calls `epoch.checked_add(1)`, latching `exhausted = true` permanently on `None` — never wraps or resets)
  - `in_flight_writers: usize` (checked increment on `begin_mutation`; while `> 0`, `snapshot_if_available()` returns `Err(CaptureUnavailable::WriterInFlight)`)
  - `uncertain: bool` + `uncertainty_reason: Option<UncertaintyReason>` (latched on ambiguous partial failure, startup invalid-document fallback, or uncommitted token `Drop`; while `true`, `snapshot_if_available()` returns `Err(CaptureUnavailable::Uncertain(reason))`)
  - `exhausted: bool` (while `true`, `snapshot_if_available()` and `recover_qualified()` both return `Err(CaptureUnavailable::EpochExhausted)`)
  - `workspace_generation: u64` (checked `checked_add(1)` on every adopted `open_workspace_inner` `workspace.replace(...)`, latching `exhausted = true` on `u64::MAX` overflow — bumped even if post-adoption `recover_orphaned_executions` subsequently fails and latches `uncertain`)
  - `startup_env: StartupEnvironmentIdentity` (immutable startup-captured `home_dir`, `scripts_source_dir`, and `build_identity` — reusing `codex_capture_owner::build_identity()` on macOS and an equivalent compile-time package/target/scripts SHA-256 on non-macOS; `snapshot_if_available_matching_env(live_env)` denies with `CaptureUnavailable::EnvironmentReplaced` if any field drifted)
- **RAII `MutationToken` (fail-closed by default):**
  - `begin_mutation(kind: MutationKind) -> MutationToken`: bumps `epoch` (or latches `exhausted`), increments `in_flight_writers`, releases `fence` immediately. **Never blocks or denies ordinary/manual writers**, even when `exhausted` or `uncertain` is already set.
  - `abort_before_effect(mut self)`: decrements `in_flight_writers` without setting `uncertain`; bumped `epoch` is **never rolled back** (any concurrent capture that started earlier is permanently invalidated).
  - `commit_clean(mut self)` / `commit_workspace_adopted(mut self)`: decrements `in_flight_writers` without setting `uncertain` (`commit_workspace_adopted` also performs checked `workspace_generation + 1`).
  - `mark_uncertain(mut self, reason: UncertaintyReason)` / `mark_uncertain_after_workspace_adopted(mut self, reason: UncertaintyReason)`: decrements `in_flight_writers` and latches `uncertain = true` permanently until qualified recovery (bumping checked `workspace_generation` when `workspace.replace(...)` already ran).
  - `Drop`: if none of the explicit terminal methods was called (e.g., panic, early `?` return after partial effect, cancelled task), automatically decrements `in_flight_writers` and latches `uncertain = true` (`UncertaintyReason::DroppedBeforeCompletion`)!
- **External evidence invalidation, replacement, and qualified recovery:**
  - `invalidate_external_evidence()`: bumps checked `epoch` under `fence` (called ONLY from lock-free sites in `AppState::bump_harness_probe_generation()`; `open_workspace_inner:3832` bumps `integration_probe_cache` directly inside its lock while covered by its Level-0 `MutationToken`).
  - `verify_publication(&self, snap: &CaptureFenceSnapshot, live_env: &StartupEnvironmentIdentity) -> Result<(), CaptureUnavailable>`: checks `owner_id == self.owner_id`, `in_flight_writers == 0`, `!uncertain`, `!exhausted`, `epoch == snap.epoch`, `workspace_generation == snap.workspace_generation`, and `live_env == &self.startup_env`.
  - `recover_qualified(&self, proof: QualifiedRecoveryProof) -> Result<u64, CaptureUnavailable>`: denies if `in_flight_writers > 0`, `exhausted`, or `proof` omits any required verified owner (catalog, workspace, hook-observation, probe-cache); otherwise bumps checked `epoch` and clears `uncertain = false`. Mere readback or a subsequent clean write **never** clears `uncertain`.
  - `ConfigurationCaptureOwner::new_replacement(...)`: allocates a new `UUIDv4` instance; snapshots from the prior `Arc` fail `owner_id` check even if both have `epoch == 1`.

### Wiring touchpoints (minimal, non-invasive)

- `crates/orkworksd/src/taskmaster/configuration_capture_owner.rs` (new): state machine, RAII `MutationToken`, `StartupEnvironmentIdentity`, `QualifiedRecoveryProof`, and unit/fault tests.
- `crates/orkworksd/src/main.rs` (plus test `AppState` constructors in `main.rs`, `http/session_handlers.rs`, `runtime/peon_runtime.rs`, `runtime/terminal_runtime.rs`, `runtime/session_runtime.rs`): hold `capture_owner: Arc<ConfigurationCaptureOwner>` on `AppState` (initialized `uncertain` if `load_for_startup` returned `Some(error)`), call `self.capture_owner.invalidate_external_evidence()` in lock-free `bump_harness_probe_generation()`.
- `crates/orkworksd/src/http/harness_handlers.rs`: acquire `MutationToken` **inside** `spawn_blocking` before `projection_lock` in `create_harness`, `update_harness`, `delete_harness_at`, and `remove_harness_profile`, resolving before returning from `spawn_blocking` (separating pre-write `RevisionChanged`/`Mutation`/`Validation` -> `abort_before_effect` from post-`replace_if_revision` I/O/panic -> `mark_uncertain`/`Drop`).
- `crates/orkworksd/src/harness/store.rs`: add `HarnessStoreError::is_pre_write_rejection()` (or typed pre/post-disk indicator) without changing existing HTTP status codes.
- `crates/orkworksd/src/session_application.rs` & `crates/orkworksd/src/runtime/retention.rs`: enroll `MutationToken` before `projection_lock` in `set_active_harnesses_at`, `open_workspace_inner`, `forget_session`, and `retention_cleanup_once_with_close_wait` (after dropping `retention_config.read().await` in Stage 2 `delete_archived_after_days > 0`), and before `workspace.lock()` in `set_active_session`. Mark `uncertain` on `revocation_persistence_failed` (`Err(Internal)`), post-revocation `edit.write` failure, post-`harness_catalog`-swap failure, post-adoption `recover_orphaned_executions` failure (`mark_uncertain_after_workspace_adopted`), or `delete_session_evidence` partial error. Keep `open_workspace_inner:3832` calling `integration_probe_cache.bump_generation()` directly (never acquiring `fence` under locks).
- `crates/orkworksd/src/session_application/sql_writes/deletion.rs` (and `metadata/workspace_memory/sql_cleanup.rs`): enroll `MutationToken` at the top of `CapturedDeletion::remove`'s `spawn_blocking` closure (for `Stage::Settings`) **before** `lane.lock_owned()`, aborting before effect on `Expired`/`Missing`/`Conflict` and fail-closing as `mark_uncertain` on any post-edit error (e.g., post-`renameat` directory `fsync` failure).
- `crates/orkworksd/src/harness_integration_application.rs` & `crates/orkworksd/src/harness_integration_codex.rs`: acquire `MutationToken` **after** `resolve_tool_gate(...).await` and **before** `projection_lock` in `mutate_harness`, `mutate_group`, and `reconcile_unreferenced`; declare `token` as the **last** field of `OwnedAction` (dropped after `_lease` and `_claim`, explicitly resolved after dropping `_claim`/`_lease` in `OwnedAction::run`); `abort_before_effect` on pre-effect rejections (`UnknownHarness`, `NoWorkspace`, `DefinitionChanged`, `WorkspaceChanged`, `RevisionConflict`, `OwnedAction::capture` `RevisionChanged`) and `mark_uncertain` on post-`reconcile`/post-`commit` errors or `spawn_blocking` join/panic errors.
- `crates/orkworksd/src/session_application/hook_observation.rs` & `crates/orkworksd/src/session_application/sql_writes/native/trust.rs`: enroll `MutationToken` before `projection_lock` in `record_codex_hook_observation` and `finish_identity_observation`, binding `token` first inside `spawn_blocking` and resolving it explicitly after dropping `Claim` and `_lease`.

## Delivery steps and verification matrix

1. **Core state-machine & fault-injection unit tests (`configuration_capture_owner.rs`, TDD):**
   - `begin_mutation` -> `snapshot_if_available` returns `WriterInFlight` while token is held (zero waiting); `commit_clean` releases drain and keeps bumped epoch so prior `CaptureFenceSnapshot` fails `verify_publication`.
   - Failure before publication (`abort_before_effect`): old snapshot stays invalid, owner becomes available again at the new epoch.
   - Failure after publication (`mark_uncertain`) and panic-induced implicit `Drop`: owner stays `Uncertain` across subsequent clean writes and readbacks; only `recover_qualified` with a complete proof (and `in_flight_writers == 0`) advances the epoch and restores availability.
   - Repeated identical bytes / `A -> B -> A` sequence: two consecutive mutations back to the original content produce `epoch + 2`, permanently invalidating the original snapshot.
   - Owner replacement (`new_replacement`): fresh `UUIDv4` invalidates old snapshots even when both have `epoch == 1`; `StartupEnvironmentIdentity` drift (`home_dir`, `scripts_source_dir`, or `build_identity`) denies capture.
   - Checked `u64` exhaustion for **both** `epoch = u64::MAX` and `workspace_generation = u64::MAX`: next mutation latches `exhausted = true` permanently (manual writer still receives a token and proceeds; `snapshot_if_available`, `verify_publication`, and `recover_qualified` all permanently return `EpochExhausted`).
2. **Real-caller enrollment & fault-injection integration tests across all 6 surfaces (`cargo test --bin orkworksd`):**
   - **Surface 1 (`HarnessStore`):** `create_harness` / `update_harness` / `delete_harness` / `remove_harness_profile` advance epoch inside `spawn_blocking`, reject concurrent capture while in flight, keep owner available on pre-write `Validation`/`RevisionChanged` error, latch `Uncertain` on injected `AtomicWriter` failure after disk write or startup invalid-document fallback (`load_for_startup`).
   - **Surface 2 (`workspace.json` & active selection):** `set_active_harnesses_at` (including identical active IDs, `A -> B -> A`, and `revocation_persistence_failed` -> `Uncertain`), `open_workspace_inner` (including same-path reopen, injected failure after `harness_catalog` swap -> `Uncertain`, and post-adoption `recover_orphaned_executions` failure bumping `workspace_generation` + latching `Uncertain`), `set_active_session`, `forget_session`, `retention_cleanup_once_with_close_wait` Stage 2, and `CapturedDeletion::remove` (`BoundSettingsCleanup::clear`) all enroll and advance epoch without changing manual responses.
   - **Surfaces 3 & 4 (Codex `OwnedAction` & non-Codex `hook-scripts/*`):** Codex `Install`/`Repair`/`Uninstall`/`Cleanup` holds `in_flight_writers > 0` across `spawn_blocking` (verified releasing `in_flight_writers` only **after** `_claim` and `_lease` drop, including on panic), non-Codex install (`claude` / `opencode`) also advances epoch because it writes `~/.orkworks/hook-scripts/*`, pre-effect rejections call `abort_before_effect`, and post-`reconcile` `.codex/hooks.json` failure latches `Uncertain`.
   - **Surface 5 (`codex-hook-observation.json`):** both `record_codex_hook_observation` and `finish_identity_observation` hold `in_flight_writers > 0` while `Claim::write` is paused via `hook_observation::testing::hold_next_write`, advance epoch on repeated identical fingerprint writes, and latch `Uncertain` on write failure.
   - **Surface 6 (replacement & probe cache):** lock-free `bump_harness_probe_generation()` advances epoch; workspace replacement bumps `workspace_generation` and invalidates prior snapshots without acquiring `fence` under `projection_lock` or `workspace.lock()`.
   - **Multi-threaded lock-order stress test:** concurrent threads exercising `HarnessStore::mutate_at`, `HarnessStore::with_locked_snapshot` (simulating `taskmaster`), `set_active_harnesses_at`, `forget_session`, `record_codex_hook_observation`, and `snapshot_if_available` / `verify_publication` under a bounded deadline prove zero deadlock and zero inversion.
3. **Full verification & review gates:**
   - All existing `orkworksd` tests pass unchanged (proving manual behavior is preserved).
   - `bash scripts/verify-repo.sh`, independent current-code review (`/code-review`), `bash scripts/doc-check.sh`, and `bash .claude/hooks/worktree-check.sh`.

## Risk assessment and review

| Dimension | Rating | Evidence and mitigation |
| --- | ---: | --- |
| Dependencies | 3 | Spans 6 audited `orkworksd` surfaces (`HarnessStore`, `session_application`, `runtime/retention`, `harness_integration_application`, `hook_observation`, `sql_writes`, `AppState`), all within one Rust binary owner. |
| Blast radius | 2 | Enrollment is nonblocking and never denies or alters manual flows; capture remains dormant with no Stage 3 producer or HTTP route. |
| State changes | 1 | In-memory process-local owner only; zero on-disk schema, user-file, or persisted-metadata changes. |
| Reversibility | 1 | Local revert of dormant module and RAII enrollment lines; no migration or data rollback required. |
| Uncertainty | 2 | Every production caller across all 6 surfaces has been audited against `8595717b` and verified by independent plan review; strict Level-0 leaf-lock ordering and Rust drop order are pinned before code. |

Total: 9/25 (all five dimensions known). Disposition: **Ready** (independent
plan review completed on 2026-11-28; all 3 P1 findings — adding `forget_session`
and `retention_cleanup_once_with_close_wait` `workspace.json` writers, fixing
`OwnedAction` struct field drop order so `token` is the last field dropped after
`_lease`/`_claim`, and keeping `open_workspace_inner:3832` from acquiring
`fence` under locks — plus all 3 P2 findings and 3 nits are incorporated).

## Verification evidence (`2026-11-28`, macOS 26.6.2 arm64, Rust 1.96.0)

- **Dormant implementation:** Added cross-platform
  `crates/orkworksd/src/taskmaster/configuration_capture_owner.rs` wired as
  `AppState::capture_owner` (strict leaf-lock `fence` with out-degree 0,
  checked `u64` `epoch` and `workspace_generation`, fail-closed RAII
  `MutationToken`, `StartupEnvironmentIdentity`, and `recover_qualified`) and
  enrolled all six audited production mutation surfaces at Level 0 without
  altering manual flows or touching `crates/orkworksd/build.rs`.
- **Stage 2 qualification suite (`5/5` consecutive passes, `0` failures):**
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd configuration_capture_owner`: `15/15` passed (`7` core unit/state-machine tests + `8` real-caller six-surface enrollment, fault-injection, and 8-thread lock-order stress tests, including `HarnessStore` injected `AtomicWriter` `WriterInFlight`/I/O failure, startup invalid document fallback, `set_active_harnesses_at` identical-ID / `A -> B -> A` / `revocation_persistence_failed`, `open_workspace` same-path reopen + partial failure, `set_active_session`, `forget_session`, `retention_cleanup_once` Stage 2, `CapturedDeletion::clear_settings` clean + `WouldBlock` failure, Codex `OwnedAction` + non-Codex `hook-scripts/*` + post-reconcile failure, JSON + SQL `codex-hook-observation.json` `hold_next_write` drain + write failure, and lock-free `bump_harness_probe_generation`).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd owned_action_drops_claim_and_lease_before_capture_token_and_latches_uncertain`: `1/1` passed.
- **Full `orkworksd` verification:**
  - `cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check`: clean.
  - `cargo build --locked --manifest-path crates/orkworksd/Cargo.toml`: clean (zero warnings in touched files).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --test '*'`: all integration test targets passed (including macOS Stage 1 `codex_custody_five_resource`).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd`: `3852/3854` passed with zero deadlocks or Rust regressions (the only 2 local failures were Node-bridged xterm/knowledge tests requiring `apps/desktop/node_modules`, absent in the fresh worktree and verified by CI).
- **Independent current-code review (`/code-review medium`):** Completed with
  disposition **Approve** after resolving 1 P1 (Unix-gating `clear_settings` /
  `FakeHome` tests and Unix-only test imports for Windows CI), 3 P2s
  (`OwnedAction::capture` taking `&mut Option<MutationToken>` so panic unwind
  never drops `token` under legacy locks, expanded real-caller fault-injection
  and 8-thread stress coverage, and `retention.rs` `stage2_config` ordering
  comment), and 3 nits.
