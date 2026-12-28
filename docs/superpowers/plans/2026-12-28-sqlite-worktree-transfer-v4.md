---
type: Implementation Plan
title: SQLite schema v4 worktree transfer parity
description: Four-slice delivery plan for schema v4 transfer_fences, dual-version backup/import/GC/upgrade parity, read-only sibling SQLite inspection, and ActivatedSql manual worktree transfer under #3879.
tags: [orkworks, sqlite, worktree, continuation, migration, planning]
status: stable
workflow_status: accepted
---

# SQLite schema v4 worktree transfer parity

**Goal:** Deliver full manual Codex-to-Claude linked-worktree transfer parity for `ActivatedSql` workspaces using SQLite schema v4 (`transfer_fences`) and read-only sibling SQLite inspection, without dual writes or automatic startup upgrades.

**Architecture:** Bump `ORDINARY_ORG_PARITY_SCHEMA_VERSION` from `3` to `4` with a `STRICT` `transfer_fences` table (`ON DELETE RESTRICT`, paired with transaction-time checks blocking tombstoning) inside `session-store/v1.sqlite`, keep cross-workspace root claims (`root-<sha256>.owner`) in `claim_dir`, inspect sibling SQLite workspaces strictly read-only under `WorkspaceLease`, keep offline `maintenance.rs` dual-version (v3/v4) for pre-upgrade backup and rollback restore, and execute transfer admission (`sessions` + conditional `organization` + predecessor/successor `transfer_fences`) in one atomic SQLite `IMMEDIATE` transaction using `org.reserve` and `ExecutionRequest`/`ExecutionGrant`.

**Tech Stack:** Rust (`crates/orkworksd`, `rusqlite`, `git2`, `tokio`, `sha2`), Markdown/OKF docs (`docs/`).

**Spec:** [SQLite schema v4 worktree transfer parity design](../specs/2026-12-28-sqlite-worktree-transfer-v4-design.md)
**Tracking:** [#3879](https://github.com/Rambolarsen/orkworks/issues/3879), [ADR 0103](../../adr/0103-sqlite-session-storage.md#amendment--2026-12-28-ordinary-schema-4-worktree-transfer-fences), [runtime contracts](../../agents/runtime-contracts.md#manual-worktree-transfer)

## Global Constraints

- One storage authority per workspace (`SessionStorage::LegacyJson` vs `SessionStorage::ActivatedSql`); zero JSON fallback or writes to `sessions/` / `session-state/` under `ActivatedSql`.
- Schema version `2` remains reserved for ADR 0106; runtime openers strictly require schema `4` and never silently upgrade schema `3` at startup.
- Offline maintenance (`inspect`, `backup`, `restore`, `upgrade`) must continue reading, validating, backing up, and restoring schema `3` workspaces and backups so pre-upgrade rollback remains functional.
- Do not hold projection, workspace, session, or input locks across SQLite `.await` points; serialize against `admit_resume` and organization actions via `org.reserve(from_id)`, per-session lanes, and `ExecutionRequest`/`ExecutionGrant`.
- Keep `sqlite-activation` disabled in packaged builds; no live workspace switches or automated orchestration activation.
- Never attach `StartupManagedRollback` to a transferred checkout; failed launch or crash preserves both fences, the root claim, and the existing checkout without auto-spawn on restart.
- Keep `LegacyJson` worktree transfer behavior and existing tests green throughout every slice.

## High-Risk Assessment

| Dimension | Score | Evidence & Mitigation |
| --- | --- | --- |
| Dependencies | 3 (Moderate) | Known internal Rust owners (`session_store/`, `session_archive.rs`, `session_application/`, `worktree_transfer.rs`); touches `backup.rs`, `activation.rs`, `maintenance.rs`, `internal_mutations.rs`, and `org_parity_protection.rs`. |
| Blast radius | 4 (Moderate-High) | Bumping `ORDINARY_ORG_PARITY_SCHEMA_VERSION` touches every SQLite opener, backup manifest, activation marker, and test fixture in `session_store/`; `LegacyJson` production workspaces stay isolated behind `SessionStorage`. |
| State changes | 3 (Moderate) | Additive SQLite schema v4 table (`transfer_fences`) with strict runtime version refusal, dual-version offline v3/v4 backup/restore, and verified pre-upgrade backup before closed-app v3 -> v4 upgrade. |
| Reversibility | 3 (Moderate) | Format-2 remains behind feature flag `sqlite-activation` (off in packaged builds); personal v3 upgrades require a verified schema-3 backup first and rollback relies on dual-version `maintenance.rs restore` of that schema-3 backup. |
| Uncertainty | 3 (Moderate) | `SchemaV3ParityStore::open_read_only`, `OrganizationStore` root claims, `ExecutionRequest`/`ExecutionGrant`, and `SessionWrites` are verified on `origin/main`, while `ActivatedSql` transfer-vs-resume concurrency, `origin.json`-absent sibling discovery, bound-worktree root-claim release, and dual-version v3/v4 backup validation require careful end-to-end tests. |
| **Total** | **16 / 25** | All five dimensions known; owner approved concrete schema v4 design and ADR 0103 amendment on 2026-12-28, authorizing Slice 1–4 implementation in order. |

## Review Focus

Six edge cases explicitly pinned by automated tests across the slices:

1. **Orphan or malformed legacy `.handover` file during JSON -> SQLite import:** a `session-state/<id>.handover` with invalid UTF-8, oversized payload (> 256 bytes), invalid session ID, or missing `sessions/<id>.json` must fail staging import closed (`StagingImportError::Rejected`) without creating a partial DB, while valid `.handover` imports preserve `initial_generation` accounting (`imported_sessions + imported_organization_rows + imported_transfer_fences`).
2. **Sibling SQLite workspace with missing `origin.json`, corruption, or pending deletion during `transfer_leases`:** a sibling workspace with SQLite cutover evidence and no `origin.json` resolves `expected_workspace` via `format.json` (checked against `workspace_hash`) and inspects `session-store/v1.sqlite` read-only; corrupt, wrong-version (v1/v2/v99), unsettled-sidecar, tombstoned, or pending-deletion sibling DBs reject the transfer (`WouldBlock`/`Conflict`) and clean up the tentative `root-<sha256>.owner` claim.
3. **Crash / hook failure between SQLite transfer commit and `finish_worktree_transfer`:** both `predecessor` and `successor` rows in `transfer_fences` and `root-<sha256>.owner` survive store reopen, block resume/archive/delete/tombstone/retention on both sessions (without stranding an uncompletable `deletion_jobs` row), preserve the checkout without rollback, and allow `finish_worktree_transfer` to delete *only* the `successor` row (`changes == 1`).
4. **Concurrent transfer vs predecessor resume / deletion / worktree-binding agent patch in `ActivatedSql`:** racing transfer admission against `admit_resume`, `CapturedOrganization`, or `apply_agent_patch_sql` never admits two writers or allows a fenced predecessor to reclaim the worktree; defense-in-depth checks inside `internal_mutations.rs`, `begin_manual_delete_on_conn`, and `apply_organization_mutation_in` reject fenced mutations with `StoreError::Conflict`.
5. **Bound-worktree transfer (`owner.managed == None`) and `Archive`/delete root-claim release:** bound transfers leave successor `organization` as `ProvenAbsent`, and removing a managed worktree (via `remove_managed_worktree_sql`, `Archive`/auto-archive, or `Delete`) or deleting a bound-worktree successor releases `root-<sha256>.owner` while keeping the predecessor permanently fenced.
6. **Version refusal and explicit closed-app v3 -> v4 upgrade + rollback:** opening a v3 DB under runtime `open_activated_workspace` returns `StoreError::Unsupported` without mutating file bytes; `workspace-storage upgrade` requires a verified v3 backup first, upgrades DB + `format.json` to v4, and `workspace-storage restore` cleanly rolls back to the verified v3 backup.

---

## Delivery Slices

### Slice 1: Schema v4 (`transfer_fences`), dual-version v3/v4 offline backup/restore/upgrade, staging import, and GC protection

**Files:**
- Modify: `crates/orkworksd/src/session_store/org_parity.rs` (bump `ORDINARY_ORG_PARITY_SCHEMA_VERSION` to `4`; add `transfer_fences` DDL (`session_id`, `owner_session_id`, `role`, nullable `canonical_root`, nullable `fenced_at`, `ON DELETE RESTRICT`) + `transfer_fences_owner` index; validate `transfer_fences` columns, index, and `PRAGMA foreign_key_list(transfer_fences)` `on_delete == "RESTRICT"` in `verify_organization_table_shape`; add parameterized read-only v3/v4 validation `open_read_only_accepting_v3_or_v4` and `compute_transfer_fences_digest`)
- Modify: `crates/orkworksd/src/session_store/org_parity_staging.rs` (import valid `session-state/<id>.handover` into `transfer_fences` with `canonical_root = NULL`, `fenced_at = NULL`; reject malformed/oversized/orphan `.handover`; add `#[serde(default)] imported_transfer_fences: usize` to `StagingImportManifest`; add optional `transfer_fence_count` / `transfer_fences_digest` to `SchemaV3BackupManifest` for dual v3/v4 support)
- Modify: `crates/orkworksd/src/session_store/backup.rs` (allow valid `<id>.handover` in Format-1 `RecoverableWorkspace` backups; add `#[serde(default, skip_serializing_if = "Option::is_none")] transfer_fence_count` and `transfer_fences_digest` to `BackupFormatSummary::Format2Sqlite`; support capturing, validating, and restoring both schema 3 and schema 4 Format-2 backups)
- Modify: `crates/orkworksd/src/session_store/org_parity_protection.rs` (add `protected_transfer_fence_count` to `WorkspaceGcProtectionDecision::Protected` and update matches in `org_parity_protection.rs` / `recovery_qualification.rs`; parameterize `precheck_sqlite_file` for v3/v4; add `inspect_sqlite_workspace_worktree_conflict(workspace_meta_dir, expected_workspace: Option<&str>, canonical_root)` targeting `session-store/v1.sqlite` with `origin.json` -> `format.json` workspace fallback and fail-closed checks on `restore-fence.json*`, `format.json.tmp`, sidecars, pending `deletion_jobs`, and tombstoned rows; exclude `transfer_fences` in `classify_stage1a_auto_archive` and `classify_stage2_auto_delete`)
- Modify: `crates/orkworksd/src/session_store/activation.rs`, `internal_inventory.rs`, `legacy_drift.rs`, `maintenance.rs`, `recovery_qualification.rs` (update `validate_retained_import_record` for `imported_transfer_fences`; account for `.handover` files in `legacy_drift.rs`; recognize healthy schema-3 workspaces as `NeedsSchemaUpgrade` in offline maintenance while keeping runtime `open_activated_workspace` v4-only; add `workspace-storage upgrade` subcommand with mandatory pre-upgrade v3 backup verification, single-transaction v3 -> v4 DDL + header/user_version/marker update, and v3 restore rollback)
- Modify: `docs/adr/0103-sqlite-session-storage.md` (already records the owner-approved 2026-12-28 schema-4 amendment; update only if implementation refines a detail)

**Interfaces:**
- Produces:
  - `ORDINARY_ORG_PARITY_SCHEMA_VERSION: i64 = 4`
  - `TransferFenceRecord { session_id: String, owner_session_id: String, role: TransferFenceRole, canonical_root: Option<String>, fenced_at: Option<String> }`
  - `inspect_sqlite_workspace_worktree_conflict(workspace_meta_dir: &Path, expected_workspace: Option<&str>, canonical_root: &Path) -> io::Result<bool>`
  - `compute_transfer_fences_digest(conn: &Connection) -> Result<(usize, String)>`
  - `maintenance::Request::Upgrade` (`workspace-storage upgrade`)

**Verification:**
- TDD tests covering: schema v4 creation & v1/v2/v3/v99 runtime refusal without byte mutation; valid & orphan/malformed `.handover` staging import + `initial_generation` verification; Format-1 backup with `.handover` & Format-2 dual v3/v4 backup capture/validation/restore; GC protection when any fence exists; `inspect_sqlite_workspace_worktree_conflict` with and without `origin.json`, corrupt DB, sidecars, pending `deletion_jobs`, and tombstones; closed-app `workspace-storage upgrade` + rollback via `workspace-storage restore` of the pre-upgrade v3 backup.
- Run: `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml session_store::` -> all pass.

---

### Slice 2: SQLite worker transfer commands, fencing guards, and sibling SQLite `transfer_leases`

**Files:**
- Modify: `crates/orkworksd/src/session_store/org_parity.rs` & `org_parity_protection.rs` & `session_store.rs` & `queries.rs` (add `pub(crate) transfer_blocked: bool` to `EffectiveOrganizationView` populated in `project_effective_organization_on_conn`; add `OrganizationMutationIntent::UpdateManagedWorktreeHooks { worktree: ManagedWorktreeRecord }`; enforce `transfer_fences` conflict checks inside `begin_manual_delete_on_conn`, `Database::organize`, and `apply_organization_mutation_in` (allowing only `UpdateManagedWorktreeHooks` on a `'successor'` fence); exclude `transfer_fences` rows in `queries.rs::retention`)
- Modify: `crates/orkworksd/src/session_store/internal_mutations.rs` (defense-in-depth transaction checks: reject `InternalMutation::Lifecycle(LifecycleMutation::Resume { .. })` and worktree-binding `InternalMutation::AgentPatch` with `StoreError::Conflict` if `session_id` has a row in `transfer_fences`)
- Modify: `crates/orkworksd/src/session_store/worker.rs` (add `Command::AdmitWorktreeTransfer` with `ExecutionRequest`/`ExecutionGrant`, `Command::FinishWorktreeTransfer`, and `Command::HasCompetingManagedWorktree`)
- Modify: `crates/orkworksd/src/session_application/sql_writes.rs` & `sql_writes/organization.rs` (expose `SessionWrites` async methods `admit_worktree_transfer`, `finish_worktree_transfer`, `has_competing_managed_worktree`, `update_managed_worktree_hooks`; update synchronous `CapturedOrganization::is_busy()` to return `self.view.transfer_blocked || self.memory.organization.pending(&self.id)`)
- Modify: `crates/orkworksd/src/session_archive.rs` (store `root_dir: PathBuf` on `OrganizationStore` so `transfer_leases` compares `self.root_dir != path` without calling `self.records.path()?`; update `transfer_leases` to inspect sibling workspaces with SQLite cutover evidence via `inspect_sqlite_workspace_worktree_conflict` under their `WorkspaceLease`; expose `acquire_transfer_root_and_leases` for SQLite admission)

**Interfaces:**
- Consumes: Slice 1 `TransferFenceRecord`, `inspect_sqlite_workspace_worktree_conflict`
- Produces:
  - `EffectiveOrganizationView.transfer_blocked: bool`
  - `SessionWrites::admit_worktree_transfer(&self, params: SqlWorktreeTransferAdmission, grant: ExecutionRequest) -> Result<(), StoreError>` (single `IMMEDIATE` transaction inserting successor `sessions`, conditional `organization` only when `owner.managed.is_some()`, and both `transfer_fences` rows)
  - `SessionWrites::finish_worktree_transfer(&self, successor_id: &str) -> Result<(), StoreError>` (deletes only `role = 'successor'` fence, requires `changes == 1`)
  - `SessionWrites::update_managed_worktree_hooks(&self, id: &str, created_at: &str, worktree: ManagedWorktreeRecord) -> Result<(), StoreError>`

**Verification:**
- TDD tests in `session_store/worker.rs`, `session_store/internal_mutations.rs`, `session_archive.rs`, and `sql_writes/` covering: atomic `AdmitWorktreeTransfer` commit and rollback for both managed and bound (`owner.managed == None`) worktrees; `FinishWorktreeTransfer` refusing predecessor ID and leaving predecessor fenced; `begin_manual_delete_on_conn` and `apply_organization_mutation_in` rejecting fenced sessions before tombstoning; `Resume` and worktree-binding `AgentPatch` blocked at the SQLite mutation layer; sibling SQLite `transfer_leases` with active/clean/corrupt/pending-deletion/`origin.json`-absent DBs cleaning up tentative `root-<sha256>.owner` on rejection.
- Run: `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml session_archive:: session_store:: sql_writes::` -> all pass.

---

### Slice 3: Runtime `ActivatedSql` transfer admission, fencing parity, and root claim release

**Files:**
- Modify: `crates/orkworksd/src/session_application/worktree_transfer.rs` (support both `LegacyJson` and `ActivatedSql` via `inspect_sql` reading via `SessionWrites` off-lock and verifying `closed_token` with `org.project_saved(...).settle()`)
- Modify: `crates/orkworksd/src/session_application.rs` (route `admit_with_transfer`, `admit_created_session_after_provision`, post-admission hook reconciliation via `update_managed_worktree_hooks`, and `CreatedRuntimeStartup` / `spawn_created_session_startup` async `finish_worktree_transfer` through `SessionWrites` under `ActivatedSql`; hold `org.reserve(&from_id)`, `writes.turn(from_id)`, `writes.turn(to_id)`, and `_leases` across `AdmitWorktreeTransfer` with `ExecutionRequest`/`ExecutionGrant` runtime-closed revalidation; ensure `StartupManagedRollback` stays `None` for transferred checkouts; release `root-<sha256>.owner` and call `retire_failed_created_session` on failed admission)
- Modify: `crates/orkworksd/src/session_application/sql_lifecycle.rs` & `session_application.rs` (surface `transfer_blocked` on `SavedSession`, enforce in `check_resume_lifecycle_state` and `admit_resume` with exact conflict message `"Worktree transferred or launch interrupted. Check the successor before recovery."`)
- Modify: `crates/orkworksd/src/session_application/sql_descriptive.rs` (enforce `transfer_blocked` and `permits_root` for both existing `meta.worktree_binding` and target `paths.binding` in both `validate_agent_patch_sql` and `apply_agent_patch_sql`)
- Modify: `crates/orkworksd/src/session_application/sql_writes/organization.rs` (release `root-<sha256>.owner` via `org.release_root` whenever `ManagedWorktreeCleanupStatus::Removed` is committed across `remove_managed_worktree_sql`, `Archive`/auto-archive, and `Delete`, and release `launch_cwd` root claim when deleting a bound-worktree successor with no protecting `managed_worktree`)

**Interfaces:**
- Consumes: Slice 2 `SessionWrites` transfer methods, `EffectiveOrganizationView.transfer_blocked`, `OrganizationStore::acquire_transfer_root_and_leases`
- Produces: End-to-end `POST /sessions/worktree-transfer` parity for `ActivatedSql` workspaces

**Verification:**
- TDD integration tests covering all four Gherkin scenarios from the design spec on `ActivatedSql` workspaces (managed + bound transfers, hook/PTY failure restart recovery, sibling SQLite competition, concurrent transfer vs resume/patch/delete races, and root-claim release on `remove_managed_worktree_sql`, `Archive`, and bound-successor `Delete`).
- Run: `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml worktree_transfer sql_lifecycle sql_descriptive capped_codex_to_claude_managed_worktree` -> all pass.

---

### Slice 4: Documentation sync, full repo verification, and review gate

**Files:**
- Modify: `docs/agents/runtime-contracts.md` (`## Manual worktree transfer`: document SQLite schema v4 `transfer_fences`, shared `claim_dir` root claim, and read-only sibling SQLite inspection)
- Modify: `docs/agents/domain-entities.md` (note `transfer_fences` durability and root-claim release on SQLite worktree removal/deletion)

**Verification:**
- `cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check`
- `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml`
- `cargo test --locked --features sqlite-activation --manifest-path crates/orkworksd/Cargo.toml`
- `pnpm --dir docs docs:build` and `bash scripts/doc-check.sh`
- Mandatory fresh-context code review (`requesting-code-review`, medium effort due to schema migration / security boundary) recorded in PR.

---

## Plan Review Disposition

- **Initial review (fresh-context `Plan Reviewer`, 2026-12-28):** `Revise` — surfaced 6 blocking gaps (real DB filename `session-store/v1.sqlite` + `origin.json`-absent fallback + `OrganizationStore.root_dir`; dual-version v3/v4 offline backup/restore/upgrade in `maintenance.rs`/`backup.rs`; `ActivatedSql` transfer-vs-resume lock ordering with `org.reserve` + `ExecutionRequest`/`ExecutionGrant` + `internal_mutations.rs` guards; `EffectiveOrganizationView.transfer_blocked` + transaction-time fencing in `begin_manual_delete_on_conn`/`apply_organization_mutation_in` before `ON DELETE RESTRICT`; bound-worktree `organization` omission + `Archive`/delete `release_root` parity; `imported_transfer_fences` generation accounting + `org.project_saved` `closed_token` + async `finish_worktree_transfer`) and 4 important refinements (`fenced_at` column + no `owner_session_id` FK, `SavedSession.transfer_blocked`, `WorkspaceGcProtectionDecision::Protected` count + FK shape check, `validate_agent_patch_sql` parity), plus recalibrated Reversibility (`3`) and Uncertainty (`3`) to `16 / 25`.
- **Re-review (fresh-context `Plan Reviewer`, 2026-12-28):** `Ready` (for owner design approval gate). All 6 blocking findings, 4 important refinements, and the `16 / 25` risk assessment verified resolved. Two non-blocking implementation notes folded into execution:
  1. In Slice 1, allow `validate_retained_import_record` (`activation.rs`) to accept retained `import-manifest.json` with `schema_version` in `[3, 4]` so upgraded v4 workspaces carrying an original v3 import manifest pass backup validation.
  2. In Slice 3, call `org.release_root(&normalize_windows_path(&launch_cwd), id)` for bound-worktree successors immediately after `begin_delete` commits (using `launch_cwd` captured beforehand), so deferred `complete_delete` never strands the root claim.
