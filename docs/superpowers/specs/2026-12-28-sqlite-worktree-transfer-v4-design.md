---
type: Design
title: SQLite schema v4 worktree transfer parity
description: Proposed schema v4 transfer_fences table, atomic SQLite transfer admission, backup/restore parity, and read-only sibling SQLite inspection for manual Codex-to-Claude worktree transfer under #3879.
tags: [orkworks, architecture, sqlite, worktree, continuation, migration]
status: stable
workflow_status: accepted
---

# SQLite schema v4 worktree transfer parity

- Status: accepted (owner approved concrete design and plan on 2026-12-28; implementation pending across Slices 1–4)
- Tracking: [#3879](https://github.com/Rambolarsen/orkworks/issues/3879), parent [#3876](https://github.com/Rambolarsen/orkworks/issues/3876)
- Builds on: [ADR 0103](../../adr/0103-sqlite-session-storage.md), [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md), [manual worktree transfer](../../agents/runtime-contracts.md#manual-worktree-transfer), [session storage spec](../../../specs/session-storage.md)
- Implementation plan: [SQLite schema v4 worktree transfer plan](../plans/2026-12-28-sqlite-worktree-transfer-v4.md)

## Problem

Manual Codex-to-Claude linked-worktree transfer ([PR #3915](https://github.com/Rambolarsen/orkworks/pull/3915), [PR #3927](https://github.com/Rambolarsen/orkworks/pull/3927)) is currently restricted to file-backed (`SessionStorage::LegacyJson`) workspaces:

1. `worktree_transfer::inspect` rejects `SessionStorage::ActivatedSql` and reads predecessor state, organization state, action tokens, and competing managers directly from legacy JSON directories (`sessions/`, `session-state/`), which [session_storage.rs](../../../crates/orkworksd/src/metadata/session_storage.rs) refuses in SQLite workspaces.
2. Per-session transfer fences (`<id>.handover`) live under `session-state/`, so `OrganizationStore::transfer_blocked(id)` returns `false` under `ActivatedSql`, `transfer_leases` calls `self.records.path()?`, and `reserve_transfer`/`finish_transfer` cannot write markers.
3. `OrganizationStore::transfer_leases` rejects any sibling workspace containing SQLite cutover evidence via `require_no_cutover_evidence`.
4. `admit_created_session_after_provision` omits transferred `managed_worktree` records from `PendingCreation::save`, writes reconciled hooks through legacy `org.set_managed_worktree`, and `spawn_created_session_startup` calls synchronous legacy `finish_transfer`.
5. SQLite worktree cleanup (`remove_managed_worktree_sql`, `Archive`, and SQLite deletion) does not release the shared `root-<sha256>.owner` claim when a managed worktree becomes `Removed` or when a bound-worktree successor is deleted.

## Design decisions

1. **Bump ordinary SQLite storage to schema version 4 with a dedicated `transfer_fences` table.**
   Per-session transfer fences belong inside `session-store/v1.sqlite` rather than stray files outside `session-state/`, keeping backup/restore, workspace GC protection, and transfer admission atomic. Schema version 2 remains reserved for [ADR 0106](../../adr/0106-joint-child-preparation.md).
2. **Keep cross-workspace root claims in shared `claim_dir` (`workspaces/root-<sha256>.owner`) and track `root_dir` on `OrganizationStore`.**
   Sibling workspaces live in separate directories and must observe root ownership without cross-writing each other's SQLite databases. Exclusive `O_CREAT | O_EXCL` creation of `root-<sha256>.owner` remains the cross-workspace mutual-exclusion boundary. Storing `root_dir: PathBuf` directly on `OrganizationStore` lets `transfer_leases` identify the current workspace without touching `self.records.path()`.
3. **Inspect sibling SQLite workspaces read-only under their `WorkspaceLease`.**
   When `transfer_leases` encounters a sibling workspace with SQLite cutover evidence, it opens `session-store/v1.sqlite` strictly read-only (accepting schema v3 or v4) to check for competing active/protected `managed_worktree` records matching `root`, failing closed on unreadable, corrupt, unsupported-version, tombstoned, unsettled-sidecar, or pending-deletion stores.
4. **No silent in-place v3 -> v4 upgrade at runtime startup; keep offline maintenance dual-version (v3/v4) for backup and rollback.**
   Runtime openers (`Database::open`, `SessionStore::open_activated_workspace`, `SchemaV4ParityStore::open`) strictly require schema 4 and refuse schema 3 without modifying bytes (`StoreError::Unsupported`). Fresh `workspace-storage switch` stages directly into schema 4. Offline `workspace-storage` maintenance (`inspect`, `backup`, `restore`, and new `upgrade`) validates, backs up, and restores both schema 3 and schema 4 so an explicit closed-app v3 -> v4 upgrade can capture and verify a pre-upgrade schema-3 backup and roll back via same-version restore.
5. **Preserve existing transfer scope and manual authority.**
   Manual Codex-to-Claude transfer remains user-confirmed, closes the predecessor first, never enables automated orchestration, and does not claim OS-wide proof that external background writers exited.

## Schema v4 DDL and invariants

```sql
CREATE TABLE transfer_fences (
 session_id TEXT PRIMARY KEY,
 owner_session_id TEXT NOT NULL,
 role TEXT NOT NULL CHECK(role IN ('predecessor','successor')),
 canonical_root TEXT CHECK(canonical_root IS NULL OR length(CAST(canonical_root AS BLOB)) BETWEEN 1 AND 4096),
 fenced_at TEXT,
 FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE RESTRICT
) STRICT;
CREATE INDEX transfer_fences_owner ON transfer_fences(owner_session_id);
```

- `PRAGMA user_version` and `store_header.schema_version` are both `4` (`ORDINARY_ORG_PARITY_SCHEMA_VERSION = 4`).
- `verify_organization_table_shape` validates exact required columns on `sessions`, `organization`, and `transfer_fences`, required indexes (`history_favorites`, `transfer_fences_owner`), and `PRAGMA foreign_key_list(transfer_fences)` confirming `on_delete == "RESTRICT"`.
- `session_id` and `owner_session_id` must pass `is_valid_session_id`; for `role = 'successor'`, `owner_session_id == session_id`; for `role = 'predecessor'`, `owner_session_id != session_id`.
- `owner_session_id` intentionally has **no** foreign key to `sessions(id)` so a fenced predecessor stays permanently fenced even if a completed successor is later deleted or when importing a legacy `.handover` marker whose successor session no longer exists.
- `canonical_root` and `fenced_at` (RFC 3339) are `NOT NULL` for every SQLite-native transfer admission and nullable **only** when importing an existing legacy `session-state/<id>.handover` marker whose file format recorded `owner_session_id` without a root path or timestamp.
- `ON DELETE RESTRICT` provides database-level defense in depth, paired with explicit transaction-time `transfer_fences` checks in `begin_manual_delete_on_conn` so a fenced session can never be tombstoned into an uncompletable `deletion_jobs` row.

## Atomic SQLite transfer protocol

### Pre-admission inspection (`worktree_transfer::inspect_sql`)

1. Reject unless `request.background_jobs_stopped`, `request.workspace == ws.path`, and `org.permits_root(&request.root, predecessor_id)`.
2. Without holding workspace or session locks across `.await`, read predecessor `sessions` row, `EffectiveOrganizationView` (including `transfer_blocked: bool`), and competing-manager check (`SELECT 1 FROM organization WHERE id != ?1 AND managed_worktree IS NOT NULL`, checking `ManagedWorktreeCleanupStatus::protects_from_deletion()` against canonical `root`) via `SessionWrites`.
3. Re-acquire short locks (`state.workspace`, `state.sessions`, `state.session_pids`) to verify runtime closed state (`runtime_closed`), exact `closed_token` match via `org.project_saved(id, &meta.created_at, Cow::Owned(key), Some(&effective_org_view)).settle()`, and `!other_live_session_uses_worktree`.
4. Validate Git worktree identity (`WorktreeBinding::resolve`, `repo.is_worktree()`, branch shorthand match, non-workspace root, HEAD OID snapshot) identical to `LegacyJson`.

### Admission, lock ordering & crash recovery (`Command::AdmitWorktreeTransfer`)

1. **In-process mutual exclusion + lane capture:**
   Under `state.workspace` lock, verify workspace/reader/lease identity and acquire `org.reserve(&from_id)` (blocking concurrent `admit_resume`, `CapturedOrganization` actions, and concurrent transfers on `from_id`) plus `writes.turn(from_id)` and `writes.turn(to_id)`. Release `state.workspace` lock before async/blocking I/O.
2. **Cross-workspace root claim + sibling leases:**
   Acquire exclusive `root-<sha256>.owner` in `claim_dir` containing `to_id`, then acquire `transfer_leases(root)` (holding `_leases` until after SQLite admission completes). For each candidate sibling workspace directory `<claim_dir>/<16-hex-hash>/` where `self.root_dir != path`:
   - If no SQLite cutover evidence exists, inspect legacy `session-state/*.json` as today.
   - If SQLite cutover evidence exists, run `inspect_sqlite_workspace_worktree_conflict(path, expected_workspace, root)` against `session-store/v1.sqlite`:
     - If `origin.json` exists, verify `workspace_hash(&origin.canonical_path) == dir_name` and require `expected_workspace = origin.canonical_path`.
     - If `origin.json` is absent, read `format.json`, verify `workspace_hash(Path::new(&marker.workspace)) == dir_name`, and use `&marker.workspace`.
     - Open `session-store/v1.sqlite` strictly read-only (`open_read_only_for_worktree_check`, accepting schema v3 or v4).
     - Fail closed (`WouldBlock` / `Conflict`) on `restore-fence.json*`, `format.json.tmp`, missing `format.json` alongside `session-store/`, unexpected `-wal`/`-shm`/`-journal` sidecars, corrupt or unsupported DB, pending `deletion_jobs`, tombstoned rows (`deleted = 1`), or any active/protected `managed_worktree` matching `root`.
   - If lease acquisition or sibling inspection fails, remove `root-<sha256>.owner` (only if still owned by `to_id`) and abort before touching SQLite.
3. **Single atomic SQLite `IMMEDIATE` transaction via `ExecutionRequest`/`ExecutionGrant`:**
   Use the existing worker `ExecutionRequest`/`ExecutionGrant` handshake (`session_store/worker.rs`) to re-verify under short locks (`state.workspace`, `state.sessions`, `state.session_pids`) that workspace/lease still match, `from_id` is still `runtime_closed`, and no live peer uses `root`, and install `to_id`'s `SessionHandle` only when granting commit. Inside the single SQLite `IMMEDIATE` transaction:
   - Re-verify `from_id` exists (`deleted = 0`), has no row in `transfer_fences`, matches expected `created_at` and `organization` state (`closed`, matching `managed_worktree` if managed).
   - Re-verify no other row in `organization` holds a protected `managed_worktree` matching `root`.
   - Re-verify `to_id` does not exist in `sessions` or `transfer_fences`.
   - Insert `sessions` row for `to_id` (with `continuation_lineage`, `worktree_binding`, `cwd = root`).
   - Insert `organization` row for `to_id` **only when `owner.managed` is `Some(...)`** (leaving bound worktrees `ProvenAbsent`, matching `LegacyJson` and `Database::create_session`).
   - Insert `transfer_fences` row `(from_id, to_id, 'predecessor', Some(canonical_root), Some(now))`.
   - Insert `transfer_fences` row `(to_id, to_id, 'successor', Some(canonical_root), Some(now))`.
   - If the transaction fails or rolls back, call `retire_failed_created_session` and release `root-<sha256>.owner` (if still owned by `to_id`).
4. **Post-admission hook reconciliation & PTY launch:**
   - Never attach `StartupManagedRollback` to a transferred checkout (existing worktree is never rolled back as newly provisioned).
   - For managed transfers (`owner.managed.is_some()`), reconcile Claude Code hooks on the existing checkout (`reconcile_provisioned_worktree_hooks`), then persist updated `hook_note` / `managed_hook_files` into SQLite via `SessionWrites::update_managed_worktree_hooks` (`OrganizationMutationIntent::UpdateManagedWorktreeHooks`, explicitly allowed while `to_id` holds a `'successor'` fence), never through `org.set_managed_worktree`.
   - Pass `writes: Option<Arc<SessionWrites>>` into `CreatedRuntimeStartup`; after confirmed PTY startup, await `writes.finish_worktree_transfer(&startup_id).await` (`DELETE FROM transfer_fences WHERE session_id = ?1 AND owner_session_id = ?1 AND role = 'successor'`, requiring `changes == 1`).
   - On hook failure, PTY startup failure, or process crash before `finish_worktree_transfer`: both `transfer_fences` rows and `root-<sha256>.owner` remain durable, the checkout is preserved, and restart never auto-spawns a replacement.

### Fencing parity & root claim release

- **`EffectiveOrganizationView.transfer_blocked`:** populate `transfer_blocked: bool` inside `project_effective_organization_on_conn` (`EXISTS(SELECT 1 FROM transfer_fences WHERE session_id = ?1)`). Synchronous `CapturedOrganization::is_busy()` returns `self.view.transfer_blocked || self.memory.organization.pending(&self.id)`.
- **Resume (`check_resume_lifecycle_state`, `sql_lifecycle::admit_resume`, `internal_mutations.rs`):** reject any session with `transfer_blocked` using the exact `"Worktree transferred or launch interrupted. Check the successor before recovery."` conflict message, plus `permits_directory`/`permits_root` checks. Defense in depth: `InternalMutation::Lifecycle(LifecycleMutation::Resume { .. })` rejects with `StoreError::Conflict` if `session_id` has any row in `transfer_fences`.
- **Agent patch (`sql_descriptive.rs`, `internal_mutations.rs`):** both `validate_agent_patch_sql` and `apply_agent_patch_sql` reject worktree-binding mutations with `Conflict` when `transfer_blocked` is true or when either existing `meta.worktree_binding` or target `paths.binding` fails `permits_root`. Defense in depth: `InternalMutation::AgentPatch` rejects worktree-binding mutations inside the SQLite transaction if `session_id` is in `transfer_fences`.
- **Organization actions, deletion & retention (`org_parity.rs`, `org_parity_protection.rs`, `queries.rs`, `session_store.rs`):** `begin_manual_delete_on_conn`, `Database::organize`, and `apply_organization_mutation_in` (for every intent except `UpdateManagedWorktreeHooks` on a `'successor'` fence) check `transfer_fences` inside the `IMMEDIATE` transaction and return `Err(StoreError::Conflict)`. Retention candidate queries (`queries.rs::retention`, `classify_stage1a_auto_archive`, `classify_stage2_auto_delete`) exclude any session present in `transfer_fences`.
- **Root claim release on SQLite worktree removal or bound-successor deletion:**
  - Whenever `ManagedWorktreeCleanupStatus::Removed` is committed across any SQLite path (`remove_managed_worktree_sql`, `CapturedOrganization::execute` on `SessionAction::Archive` / auto-archive, and SQLite deletion), call `org.release_root(&normalize_windows_path(&root), id)`.
  - When deleting a SQLite session whose `managed_worktree` is `None` or `Removed` (covering bound-worktree successors), call `org.release_root(&normalize_windows_path(&launch_cwd), id)` after deletion commits.

## Legacy import, backup/restore, workspace GC, and migration

- **Format-1 -> Format-2 staging import (`org_parity_staging.rs`, `activation.rs`, `legacy_drift.rs`):**
  - Accept valid `<session-id>.handover` files under `session-state/` whose body is a valid `owner_session_id` (UTF-8, `<= 256` bytes, `is_valid_session_id`) and whose `<session-id>` matches an imported session; populate `transfer_fences` (`role = 'successor'` when `owner == session_id`, else `'predecessor'`, `canonical_root = NULL`, `fenced_at = NULL`).
  - Reject malformed, oversized (> 256 bytes), invalid-ID, or orphan `.handover` files (missing matching `sessions/<id>.json`) with `StagingImportError::Rejected` without leaving a partial DB.
  - Add `#[serde(default)] pub(crate) imported_transfer_fences: usize` to `StagingImportManifest`, account for imported `.handover` rows in `validate_retained_import_record` (`initial_generation == imported_sessions + imported_organization_rows + imported_transfer_fences`), and account for `.handover` files in `legacy_drift.rs`.
- **Dual-version (v3/v4) offline backup, validation & restore (`backup.rs`, `org_parity_staging.rs`):**
  - Format-1 `RecoverableWorkspace` backups allow valid `<session-id>.handover` files under `session-state/` while rejecting arbitrary non-JSON/non-handover files.
  - `BackupFormatSummary::Format2Sqlite` and `SchemaV3BackupManifest` (generalized to schema 3/4) carry `#[serde(default, skip_serializing_if = "Option::is_none")] transfer_fence_count: Option<usize>` and `transfer_fences_digest: Option<String>` (`None` for schema-3 backups, `Some((count, sha256))` over `transfer_fences ORDER BY session_id ASC` for schema-4 backups).
  - Offline backup/restore validation accepts schema 3 or schema 4 while rejecting v1, v2, unknown versions, or mismatches between `schemaVersion` and presence of `transfer_fences` fields.
- **Workspace GC protection (`org_parity_protection.rs`):**
  - `WorkspaceGcProtectionDecision::Protected` tracks `protected_transfer_fence_count: usize`; any row in `transfer_fences` protects the workspace from automatic GC.
- **Explicit closed-app v3 -> v4 upgrade (`maintenance.rs`, `activation.rs`):**
  - `inspect_workspace_storage_format` / `assess_maintenance_recovery` recognizes a healthy schema-3 workspace as `NeedsSchemaUpgrade` (distinct from corruption/restore-required) for offline maintenance, while runtime `open_activated_workspace` still refuses schema 3 with `StoreError::Unsupported`.
  - Add an explicit `upgrade` subcommand to `maintenance.rs` (`workspace-storage upgrade`) that runs closed-app under `WorkspaceLease`: captures and verifies a schema-3 backup first, validates `user_version == 3`, executes `CREATE TABLE transfer_fences ...`, `CREATE INDEX transfer_fences_owner ...`, `UPDATE store_header SET schema_version = 4, generation = generation + 1 WHERE singleton = 1`, `PRAGMA user_version = 4` in one `IMMEDIATE` transaction, and atomically updates `format.json` (`schema_version: 4`).
  - Rollback uses `workspace-storage restore` against the verified pre-upgrade schema-3 backup (same-version restore per ADR 0103).

## Acceptance scenarios (Gherkin)

```gherkin
Feature: SQLite schema v4 worktree transfer parity
  Scenario: Successful Codex-to-Claude managed worktree transfer in an ActivatedSql workspace
    Given an ActivatedSql schema-4 workspace with a closed Codex session owning an active managed worktree
    And no competing legacy or SQLite sibling workspace manages that worktree root
    When the desktop submits a confirmed manual transfer with matching closed token, lineage, and digest
    Then the root claim is acquired and the successor session, managed worktree, and both transfer_fences rows commit in one SQLite transaction
    And Claude Code hooks reconcile and persist to SQLite without touching legacy session-state/
    And after confirmed PTY startup only the successor fence is removed while the predecessor stays permanently fenced

  Scenario: Failed launch or crash preserves checkout and both fences across restart
    Given a SQLite worktree transfer whose SQLite admission succeeded
    When hook reconciliation or PTY startup fails before finish_worktree_transfer
    Then both predecessor and successor transfer_fences rows and the root claim remain durable after restart
    And the existing worktree checkout is preserved without rollback deletion
    And resuming, archiving, or deleting either fenced session returns Conflict without spawning a replacement or creating a deletion job

  Scenario: Sibling SQLite workspace with an active managed worktree blocks competing transfer
    Given workspace A attempting a transfer on a linked worktree root
    And sibling workspace B has SQLite cutover evidence (with or without origin.json) with an active managed_worktree for the same canonical root
    When workspace A acquires transfer leases and inspects sibling workspace B's session-store/v1.sqlite read-only
    Then the transfer is rejected with Conflict
    And workspace A releases its tentative root claim without modifying SQLite

  Scenario: Removing a transferred managed worktree or deleting a bound successor releases the root claim
    Given a transferred Claude Code successor in an ActivatedSql workspace whose startup completed
    When its clean managed worktree is removed (via explicit removal, archive, or delete) or a bound-worktree successor is deleted
    Then the shared root-<sha256>.owner claim owned by the successor is removed
    And the predecessor remains permanently fenced in transfer_fences
```

## Out of scope

- Multi-tool automated orchestrator failover (tracked separately in [#3881](https://github.com/Rambolarsen/orkworks/issues/3881) / [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md)).
- Enabling `sqlite-activation` in packaged releases or switching any live user workspace without separate owner approval (remains gated under [#1244](https://github.com/Rambolarsen/orkworks/issues/1244)).
- Live Codex/Claude CLI network trials (separate from deterministic process-double and offline SQLite tests).
