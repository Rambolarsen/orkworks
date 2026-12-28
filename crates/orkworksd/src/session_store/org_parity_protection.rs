//! Private offline schema-3 retention/GC protection classifiers and manual Delete
//! custody/tombstone settlement ordering (ADR 0103 / ADR 0124 / #1244 Slice 3B).
//!
//! The classifiers are offline qualification. Automatic retention shares only their age
//! rules. Live cutover, scheduling and #1249 raw-replay expiry do not belong here.

use super::org_parity::{
    checked_next_revision, choice_str, decode_organization_row_on_conn,
    decode_raw_organization_row, export_all_transfer_fences_in_tx, is_valid_rfc3339_timestamp,
    session_has_transfer_fence, validate_record_for_schema_v3, SchemaV3ParityStore,
    ORDINARY_ORG_PARITY_SCHEMA_V3, ORDINARY_ORG_PARITY_SCHEMA_VERSION,
};
use super::{bump_generation, queries, recorded_state, Result, StoreError, APP_ID};
use crate::metadata::session_transactions::RevisionedSession;
use crate::session_archive::{
    is_valid_session_id, ManagedWorktreeCleanupStatus, ManagedWorktreeProjection,
    OrganizationRecord, SessionState,
};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

// The only definition of `deletion_jobs.progress`. The cleanup owner records one bit per
// file stage; manual Delete adds worktree settlement and needs every bit to complete.
pub(crate) const DELETE_PROGRESS_REPLAY: u8 = 0x01;
pub(crate) const DELETE_PROGRESS_WORKFLOW: u8 = 0x02;
pub(crate) const DELETE_PROGRESS_IMAGES: u8 = 0x04;
pub(crate) const DELETE_PROGRESS_SETTINGS: u8 = 0x08;
pub(crate) const DELETE_PROGRESS_RECOMMENDATIONS: u8 = 0x10;
pub(crate) const DELETE_PROGRESS_WORKTREE_SETTLED: u8 = 0x20;
pub(crate) const DELETE_PROGRESS_EXTERNAL_PAYLOADS: u8 = DELETE_PROGRESS_REPLAY
    | DELETE_PROGRESS_WORKFLOW
    | DELETE_PROGRESS_IMAGES
    | DELETE_PROGRESS_SETTINGS;
pub(crate) const DELETE_PROGRESS_ALL_REQUIRED: u8 = DELETE_PROGRESS_WORKTREE_SETTLED
    | DELETE_PROGRESS_EXTERNAL_PAYLOADS
    | DELETE_PROGRESS_RECOMMENDATIONS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SchemaV3RetentionPolicy {
    pub(crate) applied: bool,
    pub(crate) auto_archive_after_days: u32,
    pub(crate) delete_archived_after_days: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage1ADirectCandidate {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) organization_revision: u64,
    pub(crate) age_origin: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage1ADeferredWorktreeCandidate {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) organization_revision: u64,
    pub(crate) age_origin: String,
    pub(crate) cleanup_status: ManagedWorktreeCleanupStatus,
    pub(crate) managed_worktree: ManagedWorktreeProjection,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stage1AReport {
    pub(crate) direct_candidates: Vec<Stage1ADirectCandidate>,
    pub(crate) deferred_worktree_candidates: Vec<Stage1ADeferredWorktreeCandidate>,
    pub(crate) skipped_favorited: usize,
    pub(crate) skipped_unavailable_age: usize,
    pub(crate) skipped_not_expired: usize,
    pub(crate) skipped_live_runtime: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage2DeleteCandidate {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) metadata_revision: String,
    pub(crate) organization_revision: u64,
    pub(crate) archived_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stage2Report {
    pub(crate) candidates: Vec<Stage2DeleteCandidate>,
    pub(crate) skipped_favorited: usize,
    pub(crate) skipped_worktree: usize,
    pub(crate) skipped_unavailable_age: usize,
    pub(crate) skipped_unfinalized: usize,
    pub(crate) skipped_live_runtime: usize,
    pub(crate) skipped_not_expired: usize,
    /// Separate #1249 raw-replay expiry gate remains explicitly disabled here.
    pub(crate) raw_replay_expiry_enabled: bool,
    pub(crate) protects_all_archived_replays: bool,
}

impl Default for Stage2Report {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            skipped_favorited: 0,
            skipped_worktree: 0,
            skipped_unavailable_age: 0,
            skipped_unfinalized: 0,
            skipped_live_runtime: 0,
            skipped_not_expired: 0,
            raw_replay_expiry_enabled: false,
            protects_all_archived_replays: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceGcProtectionDecision {
    SafeToCollect {
        session_count: usize,
        checked_organization_rows: usize,
    },
    Protected {
        favorited_count: usize,
        archived_count: usize,
        protected_worktree_count: usize,
        protected_transfer_fence_count: usize,
    },
    BlockedUnknown {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ManualDeleteWorktreeOutcome {
    NoManagedWorktree,
    RemovedClean,
    PreservedDirty {
        preserved_root: String,
        notice: String,
    },
    PreservedRemovalFailed {
        preserved_root: String,
        notice: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ManualDeleteRequest {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) expected_metadata_revision: String,
    pub(crate) expected_organization_revision: u64,
    pub(crate) runtime_active: bool,
    pub(crate) now: String,
    pub(crate) worktree_outcome: Option<ManualDeleteWorktreeOutcome>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ManualDeleteAdmission {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) was_favorited: bool,
    pub(crate) progress: u8,
    pub(crate) preserved_worktree_notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingDeletionJob {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) progress: u8,
}

fn parse_utc_rfc3339(raw: &str) -> Option<DateTime<Utc>> {
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return None;
    }
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// When a closed session's time until automatic archive began, and the saved text it
/// comes from. `None` is an unreadable or future time, which protects the session.
pub(crate) fn archive_age_origin<'a>(
    last_activity: &'a str,
    restored_at: Option<&'a str>,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, &'a str)> {
    let known = |raw| Some((parse_utc_rfc3339(raw).filter(|at| *at <= now)?, raw));
    let last_activity = known(last_activity)?;
    let Some(restored_at) = restored_at else {
        return Some(last_activity);
    };
    let restored_at = known(restored_at)?;
    Some(if restored_at.0 > last_activity.0 {
        restored_at
    } else {
        last_activity
    })
}

/// When an archived session's time until automatic deletion began, by the same rule.
pub(crate) fn delete_age_origin(
    archived_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    parse_utc_rfc3339(archived_at?).filter(|at| *at <= now)
}

fn decode_canonical_session_row(
    metadata_json: &str,
    expected_id: &str,
    expected_created_at: &str,
    expected_revision: Option<&str>,
) -> Result<RevisionedSession> {
    let record: RevisionedSession =
        serde_json::from_str(metadata_json).map_err(|_| StoreError::Corrupt)?;
    if record.metadata.id != expected_id || record.metadata.created_at != expected_created_at {
        return Err(StoreError::Corrupt);
    }
    if let Some(rev) = expected_revision {
        if String::from(record.revision.clone()) != rev {
            return Err(StoreError::Corrupt);
        }
    }
    Ok(record)
}

fn decode_joined_optional_org(
    row: &rusqlite::Row<'_>,
    id: &str,
    created_at: &str,
    col_offset: usize,
) -> Result<Option<crate::session_archive::OrganizationRecord>> {
    let o_created_at: Option<String> = row.get(col_offset)?;
    let o_choice: Option<String> = row.get(col_offset + 1)?;
    let o_revision: Option<String> = row.get(col_offset + 2)?;
    let o_changed_at: Option<String> = row.get(col_offset + 3)?;
    let o_favorited: Option<i64> = row.get(col_offset + 4)?;
    let o_archived_at: Option<String> = row.get(col_offset + 5)?;
    let o_restored_at: Option<String> = row.get(col_offset + 6)?;
    let o_managed_worktree: Option<String> = row.get(col_offset + 7)?;
    match (
        o_created_at,
        o_choice,
        o_revision,
        o_changed_at,
        o_favorited,
    ) {
        (None, None, None, None, None) => Ok(None),
        (
            Some(o_created_at),
            Some(o_choice),
            Some(o_revision),
            Some(o_changed_at),
            Some(o_favorited),
        ) => Ok(Some(decode_raw_organization_row(
            id,
            created_at,
            (
                o_created_at,
                o_choice,
                o_revision,
                o_changed_at,
                o_favorited,
                o_archived_at,
                o_restored_at,
                o_managed_worktree,
            ),
        )?)),
        _ => Err(StoreError::Corrupt),
    }
}

pub(crate) fn classify_stage1a_auto_archive(
    store: &SchemaV3ParityStore,
    policy: SchemaV3RetentionPolicy,
    now: DateTime<Utc>,
    live_runtime_ids: &BTreeSet<String>,
) -> Result<Stage1AReport> {
    let mut report = Stage1AReport::default();
    if !policy.applied || policy.auto_archive_after_days == 0 {
        return Ok(report);
    }

    let threshold = Duration::days(i64::from(policy.auto_archive_after_days));
    let _budget = queries::ReadBudget::new(store.conn());
    let tx = store.conn().unchecked_transaction()?;

    let mut stmt = tx.prepare(
        "SELECT s.id, s.created_at, s.revision, s.metadata, s.favorited,
                o.created_at, o.choice, o.revision, o.changed_at,
                o.favorited, o.archived_at, o.restored_at, o.managed_worktree
         FROM sessions s
         LEFT JOIN organization o ON o.id = s.id
         WHERE s.deleted = 0 AND s.state = 'closed'
           AND NOT EXISTS (SELECT 1 FROM transfer_fences tf WHERE tf.session_id = s.id)
         ORDER BY s.id ASC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let created_at: String = row.get(1)?;
        let revision: String = row.get(2)?;
        let metadata_json: String = row.get(3)?;
        let indexed_favorited: i64 = row.get(4)?;

        let session =
            decode_canonical_session_row(&metadata_json, &id, &created_at, Some(&revision))?;
        let existing_org = decode_joined_optional_org(row, &id, &created_at, 5)?;
        let expected_fav = i64::from(existing_org.as_ref().is_some_and(|r| r.favorited));
        if indexed_favorited != expected_fav {
            return Err(StoreError::Corrupt);
        }
        if existing_org
            .as_ref()
            .is_some_and(|r| r.state == SessionState::Archived)
        {
            return Err(StoreError::Corrupt);
        }
        if recorded_state(&session.metadata) != "closed" {
            continue;
        }
        if live_runtime_ids.contains(&id) {
            report.skipped_live_runtime += 1;
            continue;
        }
        if existing_org.as_ref().is_some_and(|r| r.favorited) {
            report.skipped_favorited += 1;
            continue;
        }

        let restored_at = existing_org.as_ref().and_then(|r| r.restored_at.as_deref());
        let Some((origin_dt, age_origin)) =
            archive_age_origin(&session.metadata.last_activity, restored_at, now)
        else {
            report.skipped_unavailable_age += 1;
            continue;
        };
        let age_origin = age_origin.to_owned();
        if now.signed_duration_since(origin_dt) < threshold {
            report.skipped_not_expired += 1;
            continue;
        }

        let org_rev = existing_org.as_ref().map_or(0, |r| r.revision);
        if let Some(wt) = existing_org
            .and_then(|r| r.managed_worktree)
            .filter(|wt| wt.cleanup_status.protects_from_deletion())
        {
            let cleanup_status = wt.cleanup_status;
            report
                .deferred_worktree_candidates
                .push(Stage1ADeferredWorktreeCandidate {
                    id,
                    created_at,
                    organization_revision: org_rev,
                    age_origin,
                    cleanup_status,
                    managed_worktree: ManagedWorktreeProjection::from(wt),
                });
        } else {
            report.direct_candidates.push(Stage1ADirectCandidate {
                id,
                created_at,
                organization_revision: org_rev,
                age_origin,
            });
        }
    }
    drop(rows);
    drop(stmt);
    tx.commit()?;
    Ok(report)
}

pub(crate) fn classify_stage2_auto_delete(
    store: &SchemaV3ParityStore,
    policy: SchemaV3RetentionPolicy,
    now: DateTime<Utc>,
    live_runtime_ids: &BTreeSet<String>,
) -> Result<Stage2Report> {
    let mut report = Stage2Report::default();
    if !policy.applied || policy.delete_archived_after_days == 0 {
        return Ok(report);
    }

    let threshold = Duration::days(i64::from(policy.delete_archived_after_days));
    let _budget = queries::ReadBudget::new(store.conn());
    let tx = store.conn().unchecked_transaction()?;

    let mut stmt = tx.prepare(
        "SELECT s.id, s.created_at, s.revision, s.metadata, s.favorited,
                o.created_at, o.choice, o.revision, o.changed_at,
                o.favorited, o.archived_at, o.restored_at, o.managed_worktree
         FROM sessions s
         LEFT JOIN organization o ON o.id = s.id
         WHERE s.deleted = 0 AND s.state = 'archived'
           AND NOT EXISTS (SELECT 1 FROM transfer_fences tf WHERE tf.session_id = s.id)
         ORDER BY s.id ASC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let created_at: String = row.get(1)?;
        let revision: String = row.get(2)?;
        let metadata_json: String = row.get(3)?;
        let indexed_favorited: i64 = row.get(4)?;

        let session =
            decode_canonical_session_row(&metadata_json, &id, &created_at, Some(&revision))?;
        let Some(org) = decode_joined_optional_org(row, &id, &created_at, 5)? else {
            return Err(StoreError::Corrupt);
        };
        if org.state != SessionState::Archived || indexed_favorited != i64::from(org.favorited) {
            return Err(StoreError::Corrupt);
        }
        if live_runtime_ids.contains(&id) {
            report.skipped_live_runtime += 1;
            continue;
        }
        if recorded_state(&session.metadata) != "closed" {
            report.skipped_unfinalized += 1;
            continue;
        }
        if org.favorited {
            report.skipped_favorited += 1;
            continue;
        }
        if org
            .managed_worktree
            .as_ref()
            .is_some_and(|wt| wt.cleanup_status.protects_from_deletion())
        {
            report.skipped_worktree += 1;
            continue;
        }
        let archived_at_raw = org.archived_at.as_deref().unwrap_or_default();
        let Some(archived_at_dt) = delete_age_origin(org.archived_at.as_deref(), now) else {
            report.skipped_unavailable_age += 1;
            continue;
        };
        if now.signed_duration_since(archived_at_dt) < threshold {
            report.skipped_not_expired += 1;
            continue;
        }
        report.candidates.push(Stage2DeleteCandidate {
            id,
            created_at,
            metadata_revision: revision,
            organization_revision: org.revision,
            archived_at: archived_at_raw.to_owned(),
        });
    }
    drop(rows);
    drop(stmt);
    tx.commit()?;
    Ok(report)
}

pub(super) fn precheck_sqlite_file(
    store_path: &Path,
    accept_v3: bool,
) -> std::result::Result<i64, String> {
    let meta = std::fs::symlink_metadata(store_path)
        .map_err(|err| format!("sqlite store unavailable: {err}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("sqlite store path is not a regular non-symlink file".into());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = store_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        match std::fs::symlink_metadata(PathBuf::from(sidecar)) {
            Ok(_) => {
                return Err(format!(
                    "unsettled SQLite {suffix} sidecar present alongside sqlite store"
                ));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!("unable to inspect SQLite {suffix} sidecar: {err}"));
            }
        }
    }
    let mut header = [0u8; 100];
    let mut file = std::fs::File::open(store_path)
        .map_err(|err| format!("unable to read sqlite store header: {err}"))?;
    file.read_exact(&mut header)
        .map_err(|err| format!("truncated SQLite header in sqlite store: {err}"))?;
    if &header[0..16] != b"SQLite format 3\0" {
        return Err("store file is not a valid SQLite 3 database".into());
    }
    let user_version = i32::from_be_bytes([header[60], header[61], header[62], header[63]]);
    let app_id = i32::from_be_bytes([header[68], header[69], header[70], header[71]]);
    let version = i64::from(user_version);
    let version_ok = version == ORDINARY_ORG_PARITY_SCHEMA_VERSION
        || (accept_v3 && version == ORDINARY_ORG_PARITY_SCHEMA_V3);
    if i64::from(app_id) != APP_ID || !version_ok {
        return Err(format!(
            "unsupported SQLite application_id/user_version ({app_id}/{user_version})"
        ));
    }
    // Ordinary SQLite stores enforce DELETE rollback journal mode (1, 1); reject WAL (2, 2)
    // before opening so read-only inspection never triggers SQLite -shm sidecar creation.
    if header[18] != 1 || header[19] != 1 {
        return Err("sqlite store must use rollback DELETE journal mode (1, 1)".into());
    }
    Ok(version)
}

pub(super) fn precheck_schema_v3_sqlite_file(store_path: &Path) -> std::result::Result<(), String> {
    precheck_sqlite_file(store_path, false).map(|_| ())
}

pub(super) fn precheck_sqlite_file_accepting_v3_or_v4(
    store_path: &Path,
) -> std::result::Result<i64, String> {
    precheck_sqlite_file(store_path, true)
}

/// Strictly read-only sibling SQLite workspace check used during worktree transfer lease
/// verification. Accepts schema 3 or schema 4 without mutating bytes or creating sidecars.
/// Fails closed with `io::ErrorKind::WouldBlock` on any restore fence, temp marker, missing
/// marker, unsettled sidecar/staging file, workspace-hash mismatch, corrupt/unsupported DB,
/// pending `deletion_jobs`, or tombstoned session row.
pub(crate) fn inspect_sqlite_workspace_worktree_conflict(
    workspace_meta_dir: &Path,
    expected_workspace: Option<&str>,
    canonical_root: &Path,
) -> std::io::Result<bool> {
    use super::activation::{
        decode_activation_marker_accepting_v3_or_v4, list_session_store_entries,
        read_regular_bounded_file, ACTIVATION_MARKER_FILE, ACTIVATION_MARKER_TMP_FILE,
        FINAL_DATABASE_FILE, IMPORT_MANIFEST_FILE, MAX_ACTIVATION_MARKER_BYTES, RESTORE_FENCE_FILE,
        RESTORE_FENCE_TMP_FILE, SESSION_STORE_DIR,
    };
    use crate::workspace_runtime::{
        ensure_single_link_regular_file, workspace_hash, WorkspaceOrigin,
    };

    let busy = |reason: String| std::io::Error::new(std::io::ErrorKind::WouldBlock, reason);

    let dir_meta = std::fs::symlink_metadata(workspace_meta_dir)
        .map_err(|err| busy(format!("sibling workspace dir unreadable: {err}")))?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err(busy(
            "sibling workspace dir is not a regular directory".into(),
        ));
    }
    let dir_name = workspace_meta_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| busy("sibling workspace directory name is not valid UTF-8".into()))?;

    // Fail closed on any restore fence or temp activation marker.
    for unsettled in [
        RESTORE_FENCE_FILE,
        RESTORE_FENCE_TMP_FILE,
        ACTIVATION_MARKER_TMP_FILE,
    ] {
        match std::fs::symlink_metadata(workspace_meta_dir.join(unsettled)) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(busy(format!(
                    "unsettled {unsettled} present in sibling SQLite workspace"
                )));
            }
            Err(err) => {
                return Err(busy(format!(
                    "unable to inspect {unsettled} in sibling SQLite workspace: {err}"
                )));
            }
        }
    }

    let marker_path = workspace_meta_dir.join(ACTIVATION_MARKER_FILE);
    let marker_bytes = read_regular_bounded_file(&marker_path, MAX_ACTIVATION_MARKER_BYTES as u64)
        .map_err(|reason| {
            busy(format!(
                "sibling SQLite format.json missing or unreadable: {reason}"
            ))
        })?;
    let marker = decode_activation_marker_accepting_v3_or_v4(&marker_bytes)
        .map_err(|err| busy(format!("sibling SQLite format.json invalid: {err:?}")))?;

    let resolved_workspace = match expected_workspace {
        Some(ws) => {
            if workspace_hash(Path::new(ws)) != dir_name {
                return Err(busy(
                    "sibling expected workspace does not match directory hash".into(),
                ));
            }
            ws.to_owned()
        }
        None => {
            let origin_path = workspace_meta_dir.join("origin.json");
            match std::fs::symlink_metadata(&origin_path) {
                Ok(_) => {
                    let origin_bytes =
                        read_regular_bounded_file(&origin_path, MAX_ACTIVATION_MARKER_BYTES as u64)
                            .map_err(|reason| {
                                busy(format!("sibling origin.json is invalid: {reason}"))
                            })?;
                    let origin: WorkspaceOrigin =
                        serde_json::from_slice(&origin_bytes).map_err(|err| {
                            busy(format!(
                                "sibling origin.json is unreadable or invalid: {err}"
                            ))
                        })?;
                    if workspace_hash(&origin.canonical_path) != dir_name {
                        return Err(busy(
                            "sibling origin.json workspace hash does not match directory".into(),
                        ));
                    }
                    origin
                        .canonical_path
                        .to_str()
                        .ok_or_else(|| busy("sibling origin.json path is not valid UTF-8".into()))?
                        .to_owned()
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    if workspace_hash(Path::new(&marker.workspace)) != dir_name {
                        return Err(busy(
                            "sibling format.json workspace hash does not match directory".into(),
                        ));
                    }
                    marker.workspace.clone()
                }
                Err(err) => {
                    return Err(busy(format!(
                        "unable to inspect sibling origin.json: {err}"
                    )));
                }
            }
        }
    };

    if marker.workspace != resolved_workspace {
        return Err(busy(
            "sibling format.json workspace does not match resolved workspace".into(),
        ));
    }

    let store_dir = workspace_meta_dir.join(SESSION_STORE_DIR);
    let entries = list_session_store_entries(&store_dir)
        .map_err(|reason| busy(format!("sibling session-store invalid: {reason}")))?;
    if !entries.contains(FINAL_DATABASE_FILE) {
        return Err(busy(
            "sibling session-store/v1.sqlite missing under format.json".into(),
        ));
    }
    for name in &entries {
        if name != FINAL_DATABASE_FILE && name != IMPORT_MANIFEST_FILE {
            return Err(busy(format!(
                "unsettled artifact in sibling session-store: {name}"
            )));
        }
    }

    let db_path = store_dir.join(FINAL_DATABASE_FILE);
    ensure_single_link_regular_file(&db_path)
        .map_err(|err| busy(format!("sibling v1.sqlite ownership check failed: {err}")))?;
    precheck_sqlite_file_accepting_v3_or_v4(&db_path)
        .map_err(|reason| busy(format!("sibling v1.sqlite precheck failed: {reason}")))?;

    let store = SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(
        &db_path,
        &resolved_workspace,
    )
    .map_err(|err| busy(format!("sibling v1.sqlite failed read-only open: {err:?}")))?;
    let header = store
        .header_snapshot()
        .map_err(|err| busy(format!("sibling store_header unreadable: {err:?}")))?;
    if header.schema_version != marker.schema_version
        || header.workspace != marker.workspace
        || header.epoch != marker.epoch
        || header.import_digest.as_deref() != Some(marker.import_digest.as_str())
    {
        return Err(busy(
            "sibling format.json does not match session-store/v1.sqlite store_header".into(),
        ));
    }

    let normalized_target_root = crate::session_location::canonical_git_path(canonical_root)
        .unwrap_or_else(|_| {
            canonical_root
                .to_str()
                .map(|raw| PathBuf::from(crate::session_location::normalize_windows_path(raw)))
                .unwrap_or_else(|| canonical_root.to_path_buf())
        });

    let conflict = (|| -> Result<bool> {
        let _budget = queries::ReadBudget::new(store.conn());
        let tx = store.conn().unchecked_transaction()?;

        let pending_jobs: i64 =
            tx.query_row("SELECT COUNT(*) FROM deletion_jobs", [], |r| r.get(0))?;
        if pending_jobs > 0 {
            return Err(StoreError::Conflict);
        }
        let tombstoned: i64 =
            tx.query_row("SELECT COUNT(*) FROM sessions WHERE deleted = 1", [], |r| {
                r.get(0)
            })?;
        if tombstoned > 0 {
            return Err(StoreError::Conflict);
        }

        let mut stmt = tx.prepare(
            "SELECT o.id, s.created_at,
                    o.created_at, o.choice, o.revision, o.changed_at,
                    o.favorited, o.archived_at, o.restored_at, o.managed_worktree
             FROM organization o
             LEFT JOIN sessions s ON s.id = o.id
             WHERE o.managed_worktree IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let Some(session_created_at) = row.get::<_, Option<String>>(1)? else {
                return Err(StoreError::Corrupt);
            };
            let record = decode_raw_organization_row(
                &id,
                &session_created_at,
                (
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                ),
            )?;
            if let Some(wt) = record.managed_worktree {
                if wt.cleanup_status.protects_from_deletion() {
                    let other_root = Path::new(&wt.root);
                    let normalized_other = crate::session_location::canonical_git_path(other_root)
                        .unwrap_or_else(|_| {
                            PathBuf::from(crate::session_location::normalize_windows_path(&wt.root))
                        });
                    if normalized_other == normalized_target_root
                        || Path::new(&crate::session_location::normalize_windows_path(&wt.root))
                            == normalized_target_root
                    {
                        drop(rows);
                        drop(stmt);
                        tx.commit()?;
                        return Ok(true);
                    }
                }
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        Ok(false)
    })();

    conflict.map_err(|err| {
        busy(format!(
            "sibling SQLite worktree inspection failed: {err:?}"
        ))
    })
}

pub(crate) fn evaluate_workspace_gc_protection(
    store_path: &Path,
    workspace: &str,
) -> WorkspaceGcProtectionDecision {
    if let Err(reason) = precheck_schema_v3_sqlite_file(store_path) {
        return WorkspaceGcProtectionDecision::BlockedUnknown { reason };
    }

    let store = match SchemaV3ParityStore::open_read_only(store_path, workspace) {
        Ok(s) => s,
        Err(err) => {
            return WorkspaceGcProtectionDecision::BlockedUnknown {
                reason: format!("schema-3 store failed read-only verification: {err:?}"),
            };
        }
    };

    let inspection = (|| -> Result<WorkspaceGcProtectionDecision> {
        let _budget = queries::ReadBudget::new(store.conn());
        let tx = store.conn().unchecked_transaction()?;

        let pending_jobs: i64 =
            tx.query_row("SELECT COUNT(*) FROM deletion_jobs", [], |r| r.get(0))?;
        if pending_jobs > 0 {
            tx.commit()?;
            return Ok(WorkspaceGcProtectionDecision::BlockedUnknown {
                reason: "pending deletion jobs must settle before workspace GC".into(),
            });
        }

        let tombstoned: i64 =
            tx.query_row("SELECT COUNT(*) FROM sessions WHERE deleted = 1", [], |r| {
                r.get(0)
            })?;
        if tombstoned > 0 {
            tx.commit()?;
            return Ok(WorkspaceGcProtectionDecision::BlockedUnknown {
                reason: "tombstoned sessions must settle before workspace GC".into(),
            });
        }

        let orphan_orgs: i64 = tx.query_row(
            "SELECT COUNT(*) FROM organization o LEFT JOIN sessions s ON s.id = o.id WHERE s.id IS NULL",
            [],
            |r| r.get(0),
        )?;
        if orphan_orgs > 0 {
            return Err(StoreError::Corrupt);
        }

        let mut stmt = tx.prepare(
            "SELECT s.id, s.created_at, s.revision, s.metadata, s.state, s.favorited,
                    o.created_at, o.choice, o.revision, o.changed_at,
                    o.favorited, o.archived_at, o.restored_at, o.managed_worktree
             FROM sessions s
             LEFT JOIN organization o ON o.id = s.id
             WHERE s.deleted = 0
             ORDER BY s.id ASC",
        )?;
        let mut session_count = 0usize;
        let mut checked_organization_rows = 0usize;
        let mut favorited_count = 0usize;
        let mut archived_count = 0usize;
        let mut protected_worktree_count = 0usize;
        let mut unknown_state_count = 0usize;

        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            session_count += 1;
            let id: String = row.get(0)?;
            let created_at: String = row.get(1)?;
            let revision: String = row.get(2)?;
            let metadata_json: String = row.get(3)?;
            let indexed_state: String = row.get(4)?;
            let indexed_favorited: i64 = row.get(5)?;

            let session =
                decode_canonical_session_row(&metadata_json, &id, &created_at, Some(&revision))?;
            let org = decode_joined_optional_org(row, &id, &created_at, 6)?;
            let expected_fav = i64::from(org.as_ref().is_some_and(|r| r.favorited));
            if indexed_favorited != expected_fav {
                return Err(StoreError::Corrupt);
            }
            let expected_state = if org
                .as_ref()
                .is_some_and(|r| r.state == SessionState::Archived)
            {
                "archived"
            } else {
                recorded_state(&session.metadata)
            };
            if indexed_state != expected_state {
                return Err(StoreError::Corrupt);
            }
            if expected_state == "unknown" {
                unknown_state_count += 1;
            }
            if let Some(record) = org {
                checked_organization_rows += 1;
                if record.favorited {
                    favorited_count += 1;
                }
                if record.state == SessionState::Archived {
                    archived_count += 1;
                }
                if record
                    .managed_worktree
                    .as_ref()
                    .is_some_and(|wt| wt.cleanup_status.protects_from_deletion())
                {
                    protected_worktree_count += 1;
                }
            }
        }
        drop(rows);
        drop(stmt);
        let protected_transfer_fence_count = export_all_transfer_fences_in_tx(&tx)?.len();
        tx.commit()?;

        if unknown_state_count > 0 {
            Ok(WorkspaceGcProtectionDecision::BlockedUnknown {
                reason: format!(
                    "{unknown_state_count} session(s) have unknown recorded lifecycle state"
                ),
            })
        } else if favorited_count > 0
            || archived_count > 0
            || protected_worktree_count > 0
            || protected_transfer_fence_count > 0
        {
            Ok(WorkspaceGcProtectionDecision::Protected {
                favorited_count,
                archived_count,
                protected_worktree_count,
                protected_transfer_fence_count,
            })
        } else {
            Ok(WorkspaceGcProtectionDecision::SafeToCollect {
                session_count,
                checked_organization_rows,
            })
        }
    })();

    match inspection {
        Ok(decision) => decision,
        Err(err) => WorkspaceGcProtectionDecision::BlockedUnknown {
            reason: format!("complete protection inspection failed: {err:?}"),
        },
    }
}

pub(crate) fn begin_manual_delete(
    store: &mut SchemaV3ParityStore,
    request: ManualDeleteRequest,
) -> Result<ManualDeleteAdmission> {
    begin_manual_delete_on_conn(store.conn_mut(), request)
}

/// Shared by the parity store and the bounded worker. Settles worktree custody
/// with the tombstone, so a job never exists without a recorded outcome.
pub(super) fn begin_manual_delete_on_conn(
    conn: &mut Connection,
    request: ManualDeleteRequest,
) -> Result<ManualDeleteAdmission> {
    if !is_valid_session_id(&request.id)
        || request.created_at.is_empty()
        || !is_valid_rfc3339_timestamp(&request.now)
    {
        return Err(StoreError::Invalid("invalid manual delete request".into()));
    }
    if request.runtime_active {
        return Err(StoreError::Conflict);
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if session_has_transfer_fence(&tx, &request.id)? {
        return Err(StoreError::Conflict);
    }

    let row: Option<(String, String, String, i64)> = tx
        .query_row(
            "SELECT metadata, revision, state, favorited FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
            rusqlite::params![request.id, request.created_at],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((metadata_json, stored_revision, indexed_state, indexed_favorited)) = row else {
        return Err(StoreError::Conflict);
    };
    let session = decode_canonical_session_row(
        &metadata_json,
        &request.id,
        &request.created_at,
        Some(&stored_revision),
    )?;
    // Not closed is an ordinary refusal, even beneath a stale closed index.
    if recorded_state(&session.metadata) != "closed" {
        return Err(StoreError::Conflict);
    }
    let existing_org = decode_organization_row_on_conn(&tx, &request.id, &request.created_at)?;
    let was_favorited = existing_org.as_ref().is_some_and(|r| r.favorited);
    let expected_state = if existing_org
        .as_ref()
        .is_some_and(|r| r.state == SessionState::Archived)
    {
        "archived"
    } else {
        recorded_state(&session.metadata)
    };
    if indexed_favorited != i64::from(was_favorited) || indexed_state != expected_state {
        return Err(StoreError::Corrupt);
    }
    if stored_revision != request.expected_metadata_revision
        || !matches!(indexed_state.as_str(), "closed" | "archived")
    {
        return Err(StoreError::Conflict);
    }

    let existing_job = tx
        .query_row(
            "SELECT 1 FROM deletion_jobs WHERE id=?1",
            [&request.id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if existing_job {
        return Err(StoreError::Conflict);
    }

    let current_org_rev = existing_org.as_ref().map_or(0, |r| r.revision);
    if current_org_rev != request.expected_organization_revision {
        return Err(StoreError::Conflict);
    }

    let has_protected_worktree = existing_org
        .as_ref()
        .and_then(|r| r.managed_worktree.as_ref())
        .is_some_and(|wt| wt.cleanup_status.protects_from_deletion());

    let preserved_worktree_notice = if has_protected_worktree {
        let mut org_record = existing_org.ok_or(StoreError::Corrupt)?;
        let wt = org_record
            .managed_worktree
            .as_mut()
            .ok_or(StoreError::Corrupt)?;
        let (new_status, new_note, notice_out) = match request.worktree_outcome {
            None | Some(ManualDeleteWorktreeOutcome::NoManagedWorktree) => {
                return Err(StoreError::Invalid(
                    "managed worktree custody outcome required before manual delete".into(),
                ));
            }
            Some(ManualDeleteWorktreeOutcome::RemovedClean) => {
                (ManagedWorktreeCleanupStatus::Removed, None, None)
            }
            Some(ManualDeleteWorktreeOutcome::PreservedDirty {
                preserved_root,
                notice,
            }) => {
                if preserved_root != wt.root || notice.trim().is_empty() {
                    return Err(StoreError::Invalid(
                        "preserved dirty worktree notice must match attached root and be non-empty"
                            .into(),
                    ));
                }
                (
                    ManagedWorktreeCleanupStatus::RetainedDirty,
                    Some(notice.clone()),
                    Some(notice),
                )
            }
            Some(ManualDeleteWorktreeOutcome::PreservedRemovalFailed {
                preserved_root,
                notice,
            }) => {
                if preserved_root != wt.root || notice.trim().is_empty() {
                    return Err(StoreError::Invalid(
                        "preserved failed worktree notice must match attached root and be non-empty"
                            .into(),
                    ));
                }
                (
                    ManagedWorktreeCleanupStatus::RemovalFailed,
                    Some(notice.clone()),
                    Some(notice),
                )
            }
        };
        wt.cleanup_status = new_status;
        wt.cleanup_note = new_note;
        org_record.revision = checked_next_revision(current_org_rev)?;
        org_record.changed_at = request.now.clone();
        let worktree_json = fit_final_custody(&mut org_record)?;
        let choice = choice_str(org_record.state)?;
        let updated = tx.execute(
            "UPDATE organization
             SET choice=?3, revision=?4, changed_at=?5, favorited=?6, archived_at=?7, restored_at=?8, managed_worktree=?9
             WHERE id=?1 AND created_at=?2 AND revision=?10",
            rusqlite::params![
                org_record.session_id,
                org_record.created_at,
                choice,
                org_record.revision.to_string(),
                org_record.changed_at,
                i64::from(org_record.favorited),
                org_record.archived_at,
                org_record.restored_at,
                worktree_json,
                current_org_rev.to_string(),
            ],
        )?;
        if updated != 1 {
            return Err(StoreError::Conflict);
        }
        notice_out
    } else {
        match request.worktree_outcome {
            None | Some(ManualDeleteWorktreeOutcome::NoManagedWorktree) => None,
            Some(ManualDeleteWorktreeOutcome::RemovedClean)
                if existing_org
                    .as_ref()
                    .and_then(|r| r.managed_worktree.as_ref())
                    .is_some() =>
            {
                None
            }
            _ => {
                return Err(StoreError::Invalid(
                    "unexpected managed worktree outcome when no active worktree is attached"
                        .into(),
                ));
            }
        }
    };

    tx.execute(
        "INSERT INTO deletion_jobs (id, created_at, progress) VALUES (?1, ?2, ?3)",
        rusqlite::params![
            request.id,
            request.created_at,
            DELETE_PROGRESS_WORKTREE_SETTLED
        ],
    )?;
    tx.execute(
        "UPDATE sessions SET deleted = 1 WHERE id=?1 AND created_at=?2 AND deleted=0",
        rusqlite::params![request.id, request.created_at],
    )?;
    tx.execute(
        "DELETE FROM metadata_search WHERE rowid=(SELECT search_rowid FROM sessions WHERE id=?1 AND created_at=?2)",
        rusqlite::params![request.id, request.created_at],
    )?;
    bump_generation(&tx)?;
    tx.commit()?;

    Ok(ManualDeleteAdmission {
        id: request.id,
        created_at: request.created_at,
        was_favorited,
        progress: DELETE_PROGRESS_WORKTREE_SETTLED,
        preserved_worktree_notice,
    })
}

pub(crate) fn advance_manual_delete_progress(
    store: &mut SchemaV3ParityStore,
    id: &str,
    created_at: &str,
    stage_bits: u8,
) -> Result<u8> {
    if !is_valid_session_id(id)
        || created_at.is_empty()
        || stage_bits == 0
        || (stage_bits & !DELETE_PROGRESS_ALL_REQUIRED) != 0
    {
        return Err(StoreError::Invalid(
            "invalid manual delete progress update".into(),
        ));
    }
    let tx = store
        .conn_mut()
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: Option<u8> = tx
        .query_row(
            "SELECT j.progress
             FROM deletion_jobs j
             INNER JOIN sessions s ON s.id = j.id AND s.created_at = j.created_at
             WHERE j.id=?1 AND j.created_at=?2 AND s.deleted = 1",
            rusqlite::params![id, created_at],
            |r| r.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Err(StoreError::Conflict);
    };
    let next = current | stage_bits;
    if next != current {
        tx.execute(
            "UPDATE deletion_jobs SET progress=?3 WHERE id=?1 AND created_at=?2",
            rusqlite::params![id, created_at, next],
        )?;
    }
    tx.commit()?;
    Ok(next)
}

pub(crate) fn complete_manual_delete(
    store: &mut SchemaV3ParityStore,
    id: &str,
    created_at: &str,
) -> Result<()> {
    if !is_valid_session_id(id) || created_at.is_empty() {
        return Err(StoreError::Invalid(
            "invalid manual delete completion request".into(),
        ));
    }
    let tx = store
        .conn_mut()
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    complete_manual_delete_in(&tx, id, created_at)?;
    tx.commit()?;
    Ok(())
}

/// Encode the last custody record of a deleted session. Nothing removes this
/// worktree later, so notes and hook evidence give way before a full record or
/// raw Git output can block the delete. The root always stays, and the caller's
/// receipt still carries the whole notice.
fn fit_final_custody(record: &mut OrganizationRecord) -> Result<Option<String>> {
    let first = validate_record_for_schema_v3(record);
    if first.is_ok() {
        return first;
    }
    if let Some(worktree) = record.managed_worktree.as_mut() {
        worktree.cleanup_note = None;
        worktree.hook_note = None;
        worktree.managed_hook_files.clear();
    }
    validate_record_for_schema_v3(record)
}

/// The only statement that removes a tombstone and its job. Visible history does
/// not change here, so existing history cursors stay valid.
pub(super) fn complete_manual_delete_in(
    tx: &Transaction<'_>,
    id: &str,
    created_at: &str,
) -> Result<()> {
    let progress: Option<u8> = tx
        .query_row(
            "SELECT j.progress
             FROM deletion_jobs j
             INNER JOIN sessions s ON s.id = j.id AND s.created_at = j.created_at
             WHERE j.id=?1 AND j.created_at=?2 AND s.deleted = 1",
            rusqlite::params![id, created_at],
            |r| r.get(0),
        )
        .optional()?;
    let Some(progress) = progress else {
        return Err(StoreError::Conflict);
    };
    if (progress & DELETE_PROGRESS_ALL_REQUIRED) != DELETE_PROGRESS_ALL_REQUIRED {
        return Err(StoreError::Conflict);
    }
    let deleted = tx.execute(
        "DELETE FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=1",
        rusqlite::params![id, created_at],
    )?;
    if deleted != 1 {
        return Err(StoreError::Conflict);
    }
    Ok(())
}

pub(crate) fn list_pending_deletions(
    store: &SchemaV3ParityStore,
    limit: usize,
) -> Result<Vec<PendingDeletionJob>> {
    if limit == 0 || limit > 100 {
        return Err(StoreError::Invalid(
            "pending deletions limit out of range".into(),
        ));
    }
    let _budget = queries::ReadBudget::new(store.conn());
    let tx = store.conn().unchecked_transaction()?;
    let mut stmt = tx.prepare(
        "SELECT j.id, j.created_at, j.progress, s.deleted
         FROM deletion_jobs j
         LEFT JOIN sessions s ON s.id = j.id AND s.created_at = j.created_at
         ORDER BY j.id ASC
         LIMIT ?1",
    )?;
    let rows: Vec<(String, String, u8, Option<i64>)> = stmt
        .query_map([limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    tx.commit()?;

    let mut jobs = Vec::with_capacity(rows.len());
    for (id, created_at, progress, deleted) in rows {
        if deleted != Some(1) || !is_valid_session_id(&id) || created_at.is_empty() {
            return Err(StoreError::Corrupt);
        }
        jobs.push(PendingDeletionJob {
            id,
            created_at,
            progress,
        });
    }
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_archive::{ManagedHookFileRecord, ManagedWorktreeRecord};
    use crate::session_store::org_parity::{
        EffectiveOrganizationLookup, OrganizationLookup, OrganizationMutation,
        OrganizationMutationIntent,
    };
    use rusqlite::Connection;
    use sha2::{Digest, Sha256};

    const WORKSPACE: &str = "/workspace/org-parity-protection";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const OLD_ACTIVITY: &str = "2026-01-02T00:00:00Z";
    const RECENT_ACTIVITY: &str = "2026-02-25T00:00:00Z";
    const OLD_ARCHIVED: &str = "2026-01-05T00:00:00Z";
    const FUTURE_TS: &str = "2026-06-01T00:00:00Z";
    const NOW_ISO: &str = "2026-03-01T00:00:00Z";

    fn now_utc() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(NOW_ISO)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn session_doc(
        id: &str,
        created_at: &str,
        status: &str,
        last_activity: &str,
    ) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            &format!("Session {id}"),
            WORKSPACE,
            status,
            created_at,
            last_activity,
        );
        meta.harness = "codex".into();
        if status == "ended" {
            meta.lifecycle = "dead".into();
            meta.lifecycle_phase = "ended".into();
        } else {
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
        }
        let mut doc = serde_json::to_value(meta).unwrap();
        doc["metadataRevision"] = serde_json::json!("1");
        doc
    }

    fn sample_worktree(id: &str, status: ManagedWorktreeCleanupStatus) -> ManagedWorktreeRecord {
        ManagedWorktreeRecord {
            root: format!("/work/trees/{id}"),
            common_dir: "/work/repo/.git".into(),
            branch: format!("feat/{id}"),
            base_ref: "main".into(),
            cleanup_status: status,
            cleanup_note: None,
            hook_note: Some("installed".into()),
            managed_hook_files: vec![ManagedHookFileRecord {
                relative_path: ".claude/settings.local.json".into(),
                sha256: "deadbeef".into(),
            }],
        }
    }

    #[test]
    fn manual_delete_drops_a_note_that_cannot_be_stored_instead_of_refusing() {
        for (padding, notice) in [
            ("x".repeat(3500), "uncommitted ".repeat(40)),
            ("x".into(), "git said \u{1b}[31mno".to_owned()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("full.sqlite");
            let mut store = SchemaV3ParityStore::create(&path, WORKSPACE).unwrap();
            store
                .insert_session(session_doc("full", CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            let mut worktree = sample_worktree("full", ManagedWorktreeCleanupStatus::Active);
            worktree.hook_note = Some(padding);
            let root = worktree.root.clone();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: "full".into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: NOW_ISO.into(),
                    intent: OrganizationMutationIntent::AttachManagedWorktree { worktree },
                })
                .unwrap();
            let admitted = begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "full".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 1,
                    runtime_active: false,
                    now: NOW_ISO.into(),
                    worktree_outcome: Some(ManualDeleteWorktreeOutcome::PreservedDirty {
                        preserved_root: root.clone(),
                        notice: notice.clone(),
                    }),
                },
            )
            .unwrap();
            assert_eq!(admitted.preserved_worktree_notice, Some(notice));
            let tx = store.conn_mut().transaction().unwrap();
            let kept = decode_organization_row_on_conn(&tx, "full", CREATED)
                .unwrap()
                .unwrap()
                .managed_worktree
                .unwrap();
            assert_eq!(kept.root, root);
            assert_eq!(
                kept.cleanup_status,
                ManagedWorktreeCleanupStatus::RetainedDirty
            );
            assert_eq!(kept.cleanup_note, None);
        }
    }

    #[test]
    fn stage1a_classifier_respects_applied_gate_favorites_restored_clock_worktree_deferral_and_unavailable_ages(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("stage1a.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        // 1. Direct eligible: plain old closed session.
        store
            .insert_session(session_doc("plain-old", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        // 2. Direct eligible: old closed session whose managed worktree is already Removed.
        store
            .insert_session(session_doc("wt-removed", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-removed".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree("wt-removed", ManagedWorktreeCleanupStatus::Removed),
                },
            })
            .unwrap();
        // 3. Deferred worktree eligible: old closed session with Active worktree (routed, not excluded!).
        store
            .insert_session(session_doc("wt-active", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-active".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree("wt-active", ManagedWorktreeCleanupStatus::Active),
                },
            })
            .unwrap();
        // 4. Protected by Favorite.
        store
            .insert_session(session_doc("fav-old", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "fav-old".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        // 5. Protected by recent restoredAt (max(lastActivity, restoredAt) wins over old lastActivity).
        store
            .insert_session(session_doc(
                "restored-fresh",
                CREATED,
                "ended",
                OLD_ACTIVITY,
            ))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "restored-fresh".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "restored-fresh".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: RECENT_ACTIVITY.into(),
                intent: OrganizationMutationIntent::Restore,
            })
            .unwrap();
        // 6. Future lastActivity -> unavailable age (never coerced to age 0).
        store
            .insert_session(session_doc("future-act", CREATED, "ended", FUTURE_TS))
            .unwrap();
        // 7. Live runtime override -> skipped even when SQL says closed.
        store
            .insert_session(session_doc("live-override", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();

        // 3b. Deferred worktree eligible: RetainedDirty and RemovalFailed are also deferred (not excluded).
        for (id, status) in [
            ("wt-dirty", ManagedWorktreeCleanupStatus::RetainedDirty),
            ("wt-failed", ManagedWorktreeCleanupStatus::RemovalFailed),
        ] {
            store
                .insert_session(session_doc(id, CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: id.into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: OLD_ACTIVITY.into(),
                    intent: OrganizationMutationIntent::AttachManagedWorktree {
                        worktree: sample_worktree(id, status),
                    },
                })
                .unwrap();
        }
        // 6b. Malformed lastActivity and future restoredAt -> both unavailable age.
        store
            .insert_session(session_doc("bad-act", CREATED, "ended", "not-rfc3339"))
            .unwrap();
        store
            .insert_session(session_doc(
                "future-restored",
                CREATED,
                "ended",
                OLD_ACTIVITY,
            ))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "future-restored".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "future-restored".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: FUTURE_TS.into(),
                intent: OrganizationMutationIntent::Restore,
            })
            .unwrap();

        let live: BTreeSet<String> = ["live-override".to_owned()].into_iter().collect();

        // Unapplied policy or 0-day threshold never admits any automatic candidates.
        for disabled in [
            SchemaV3RetentionPolicy {
                applied: false,
                auto_archive_after_days: 14,
                delete_archived_after_days: 0,
            },
            SchemaV3RetentionPolicy {
                applied: true,
                auto_archive_after_days: 0,
                delete_archived_after_days: 0,
            },
        ] {
            let report = classify_stage1a_auto_archive(&store, disabled, now_utc(), &live).unwrap();
            assert!(report.direct_candidates.is_empty());
            assert!(report.deferred_worktree_candidates.is_empty());
        }

        let policy = SchemaV3RetentionPolicy {
            applied: true,
            auto_archive_after_days: 14,
            delete_archived_after_days: 0,
        };
        let report = classify_stage1a_auto_archive(&store, policy, now_utc(), &live).unwrap();
        assert_eq!(
            report
                .direct_candidates
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["plain-old", "wt-removed"]
        );
        assert_eq!(
            report
                .deferred_worktree_candidates
                .iter()
                .map(|c| (c.id.as_str(), c.cleanup_status))
                .collect::<Vec<_>>(),
            vec![
                ("wt-active", ManagedWorktreeCleanupStatus::Active),
                ("wt-dirty", ManagedWorktreeCleanupStatus::RetainedDirty),
                ("wt-failed", ManagedWorktreeCleanupStatus::RemovalFailed),
            ]
        );
        assert_eq!(report.skipped_favorited, 1);
        assert_eq!(report.skipped_not_expired, 1);
        assert_eq!(report.skipped_unavailable_age, 3);
        assert_eq!(report.skipped_live_runtime, 1);

        // Tampered organization row fails closed with Corrupt (never silently treated as eligible).
        store
            .conn_mut()
            .execute(
                "UPDATE organization SET revision='01' WHERE id='fav-old'",
                [],
            )
            .unwrap();
        assert!(matches!(
            classify_stage1a_auto_archive(&store, policy, now_utc(), &live),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn stage2_classifier_enforces_archived_at_favorite_worktree_finalization_and_replay_separation()
    {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("stage2.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        let seed_archived = |store: &mut SchemaV3ParityStore, id: &str, archived_at: &str| {
            store
                .insert_session(session_doc(id, CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: id.into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: archived_at.into(),
                    intent: OrganizationMutationIntent::Archive { cleanup: None },
                })
                .unwrap();
        };

        // 1. Eligible plain archived past threshold.
        seed_archived(&mut store, "arch-plain", OLD_ARCHIVED);
        // 2. Eligible archived with Removed worktree past threshold.
        store
            .insert_session(session_doc(
                "arch-wt-removed",
                CREATED,
                "ended",
                OLD_ACTIVITY,
            ))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-wt-removed".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree(
                        "arch-wt-removed",
                        ManagedWorktreeCleanupStatus::Removed,
                    ),
                },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-wt-removed".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: OLD_ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        // 3. Protected by Favorite.
        seed_archived(&mut store, "arch-fav", OLD_ARCHIVED);
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-fav".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: OLD_ARCHIVED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        // 4. Protected by non-removed worktree (RetainedDirty).
        store
            .insert_session(session_doc("arch-wt-dirty", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-wt-dirty".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree(
                        "arch-wt-dirty",
                        ManagedWorktreeCleanupStatus::RetainedDirty,
                    ),
                },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-wt-dirty".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: OLD_ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        // 5. Missing archived_at -> unavailable age (never uses lastActivity or scan clock).
        store
            .insert_session(session_doc("arch-no-date", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        let no_date_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 2, "sessionId": "arch-no-date", "createdAt": CREATED,
            "state": "archived", "favorited": false, "archivedAt": null,
            "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": OLD_ARCHIVED
        }))
        .unwrap();
        store
            .import_legacy_organization_bytes("arch-no-date", CREATED, &no_date_bytes)
            .unwrap();
        // 6. Future archived_at -> unavailable age.
        seed_archived(&mut store, "arch-future", FUTURE_TS);
        // 7. Recent archived_at -> not expired.
        seed_archived(&mut store, "arch-fresh", RECENT_ACTIVITY);
        // 8. Producer lifecycle regression -> unfinalized, excluded from Stage 2.
        seed_archived(&mut store, "arch-regressed", OLD_ARCHIVED);
        let mut regressed = session_doc("arch-regressed", CREATED, "running", OLD_ACTIVITY);
        regressed["metadataRevision"] = serde_json::json!("2");
        store.upsert_session_metadata(regressed).unwrap();
        // 9. Live runtime override -> excluded from Stage 2.
        seed_archived(&mut store, "arch-live", OLD_ARCHIVED);

        let live: BTreeSet<String> = ["arch-live".to_owned()].into_iter().collect();
        let policy = SchemaV3RetentionPolicy {
            applied: true,
            auto_archive_after_days: 0,
            delete_archived_after_days: 30,
        };
        // Unapplied policy or 0-day threshold never admits Stage 2 candidates.
        for disabled in [
            SchemaV3RetentionPolicy {
                applied: false,
                auto_archive_after_days: 0,
                delete_archived_after_days: 30,
            },
            SchemaV3RetentionPolicy {
                applied: true,
                auto_archive_after_days: 0,
                delete_archived_after_days: 0,
            },
        ] {
            let report = classify_stage2_auto_delete(&store, disabled, now_utc(), &live).unwrap();
            assert!(report.candidates.is_empty());
            assert!(!report.raw_replay_expiry_enabled);
            assert!(report.protects_all_archived_replays);
        }

        let report = classify_stage2_auto_delete(&store, policy, now_utc(), &live).unwrap();
        assert!(!report.raw_replay_expiry_enabled);
        assert!(report.protects_all_archived_replays);
        assert_eq!(
            report
                .candidates
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["arch-plain", "arch-wt-removed"]
        );
        assert_eq!(report.candidates[0].metadata_revision, "1");
        assert_eq!(report.candidates[0].organization_revision, 1);
        assert_eq!(report.skipped_favorited, 1);
        assert_eq!(report.skipped_worktree, 1);
        assert_eq!(report.skipped_unavailable_age, 2);
        assert_eq!(report.skipped_not_expired, 1);
        assert_eq!(report.skipped_unfinalized, 1);
        assert_eq!(report.skipped_live_runtime, 1);
    }

    #[test]
    fn workspace_gc_protection_blocks_on_protected_classes_pending_deletions_and_unknown_or_corrupt_stores(
    ) {
        let dir = tempfile::tempdir().unwrap();

        // Missing store -> BlockedUnknown.
        assert!(matches!(
            evaluate_workspace_gc_protection(&dir.path().join("missing.sqlite"), WORKSPACE),
            WorkspaceGcProtectionDecision::BlockedUnknown { .. }
        ));

        // Schema-1 store -> BlockedUnknown.
        let v1_path = dir.path().join("v1.sqlite");
        crate::session_store::org_parity::create_legacy_schema_v1_fixture(&v1_path, WORKSPACE);
        assert!(matches!(
            evaluate_workspace_gc_protection(&v1_path, WORKSPACE),
            WorkspaceGcProtectionDecision::BlockedUnknown { .. }
        ));

        // Plain closed + Removed worktree store -> SafeToCollect (and read-only: no byte changes).
        let safe_path = dir.path().join("safe.sqlite");
        {
            let mut store = SchemaV3ParityStore::create(&safe_path, WORKSPACE).unwrap();
            store
                .insert_session(session_doc("s1", CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            store
                .insert_session(session_doc("s2", CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: "s2".into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: OLD_ACTIVITY.into(),
                    intent: OrganizationMutationIntent::AttachManagedWorktree {
                        worktree: sample_worktree("s2", ManagedWorktreeCleanupStatus::Removed),
                    },
                })
                .unwrap();
        }
        let hash_before = hex::encode(Sha256::digest(std::fs::read(&safe_path).unwrap()));
        assert_eq!(
            evaluate_workspace_gc_protection(&safe_path, WORKSPACE),
            WorkspaceGcProtectionDecision::SafeToCollect {
                session_count: 2,
                checked_organization_rows: 1,
            }
        );
        assert_eq!(
            hex::encode(Sha256::digest(std::fs::read(&safe_path).unwrap())),
            hash_before
        );
        assert!(!dir.path().join("safe.sqlite-wal").exists());
        assert!(!dir.path().join("safe.sqlite-shm").exists());
        // Foreign workspace -> BlockedUnknown.
        assert!(matches!(
            evaluate_workspace_gc_protection(&safe_path, "/foreign"),
            WorkspaceGcProtectionDecision::BlockedUnknown { .. }
        ));

        // Symlinked store path -> BlockedUnknown.
        #[cfg(unix)]
        {
            let link_path = dir.path().join("safe-link.sqlite");
            std::os::unix::fs::symlink(&safe_path, &link_path).unwrap();
            assert!(matches!(
                evaluate_workspace_gc_protection(&link_path, WORKSPACE),
                WorkspaceGcProtectionDecision::BlockedUnknown { .. }
            ));
        }

        // Reserved linked schema-2 DB -> BlockedUnknown.
        {
            let v2_path = dir.path().join("v2.sqlite");
            std::fs::copy(&safe_path, &v2_path).unwrap();
            let conn = Connection::open(&v2_path).unwrap();
            conn.pragma_update(None, "user_version", 2_i64).unwrap();
            conn.execute("UPDATE store_header SET schema_version=2", [])
                .unwrap();
            drop(conn);
            assert!(matches!(
                evaluate_workspace_gc_protection(&v2_path, WORKSPACE),
                WorkspaceGcProtectionDecision::BlockedUnknown { .. }
            ));
        }

        // WAL-mode schema-3 DB -> BlockedUnknown before opening, without creating -shm sidecar.
        {
            let wal_db = dir.path().join("wal-mode.sqlite");
            let mut raw = std::fs::read(&safe_path).unwrap();
            raw[18] = 2;
            raw[19] = 2;
            std::fs::write(&wal_db, raw).unwrap();
            assert!(matches!(
                evaluate_workspace_gc_protection(&wal_db, WORKSPACE),
                WorkspaceGcProtectionDecision::BlockedUnknown { .. }
            ));
            assert!(!dir.path().join("wal-mode.sqlite-shm").exists());
        }

        // Pre-existing -wal or -journal sidecar alongside DB -> BlockedUnknown.
        for suffix in ["-wal", "-journal"] {
            let sidecar_db = dir.path().join(format!("sidecar{suffix}.sqlite"));
            std::fs::copy(&safe_path, &sidecar_db).unwrap();
            let sidecar_file = dir.path().join(format!("sidecar{suffix}.sqlite{suffix}"));
            std::fs::write(&sidecar_file, b"unsettled").unwrap();
            assert!(matches!(
                evaluate_workspace_gc_protection(&sidecar_db, WORKSPACE),
                WorkspaceGcProtectionDecision::BlockedUnknown { .. }
            ));
        }

        // Unresolved/unknown recorded session lifecycle (without organization row) -> BlockedUnknown.
        {
            let unknown_lifecycle_path = dir.path().join("unknown-lifecycle.sqlite");
            {
                let mut store =
                    SchemaV3ParityStore::create(&unknown_lifecycle_path, WORKSPACE).unwrap();
                let mut doc = session_doc("unknown-1", CREATED, "ended", OLD_ACTIVITY);
                doc["lifecycle"] = serde_json::json!("unknown");
                doc["lifecyclePhase"] = serde_json::json!("unknown");
                store.insert_session(doc).unwrap();
            }
            match evaluate_workspace_gc_protection(&unknown_lifecycle_path, WORKSPACE) {
                WorkspaceGcProtectionDecision::BlockedUnknown { reason } => {
                    assert!(
                        reason.contains("unknown recorded lifecycle state"),
                        "unexpected BlockedUnknown reason: {reason}"
                    );
                }
                other => {
                    panic!("expected BlockedUnknown for unknown recorded lifecycle, got {other:?}")
                }
            }
        }

        // Drifted sessions.state='archived' without organization row -> BlockedUnknown (never SafeToCollect).
        {
            let drifted_state = dir.path().join("state-drift.sqlite");
            std::fs::copy(&safe_path, &drifted_state).unwrap();
            let conn = Connection::open(&drifted_state).unwrap();
            conn.execute("UPDATE sessions SET state='archived' WHERE id='s1'", [])
                .unwrap();
            drop(conn);
            assert!(matches!(
                evaluate_workspace_gc_protection(&drifted_state, WORKSPACE),
                WorkspaceGcProtectionDecision::BlockedUnknown { .. }
            ));
        }

        // Protected classes: Favorite, Archived, non-removed worktree each protect workspace.
        for (name, mutation) in [
            (
                "fav",
                OrganizationMutationIntent::SetFavorited { favorited: true },
            ),
            (
                "arch",
                OrganizationMutationIntent::Archive { cleanup: None },
            ),
            (
                "wt",
                OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree("s1", ManagedWorktreeCleanupStatus::RetainedDirty),
                },
            ),
        ] {
            let p = dir.path().join(format!("prot-{name}.sqlite"));
            {
                let mut store = SchemaV3ParityStore::create(&p, WORKSPACE).unwrap();
                store
                    .insert_session(session_doc("s1", CREATED, "ended", OLD_ACTIVITY))
                    .unwrap();
                store
                    .apply_organization_mutation(OrganizationMutation {
                        id: "s1".into(),
                        created_at: CREATED.into(),
                        expected_revision: 0,
                        now: OLD_ARCHIVED.into(),
                        intent: mutation,
                    })
                    .unwrap();
            }
            assert!(
                matches!(
                    evaluate_workspace_gc_protection(&p, WORKSPACE),
                    WorkspaceGcProtectionDecision::Protected { .. }
                ),
                "case {name} must protect workspace"
            );
        }

        // Pending deletion job -> BlockedUnknown.
        let pending_path = dir.path().join("pending.sqlite");
        {
            let mut store = SchemaV3ParityStore::create(&pending_path, WORKSPACE).unwrap();
            store
                .insert_session(session_doc("s1", CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "s1".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 0,
                    runtime_active: false,
                    now: NOW_ISO.into(),
                    worktree_outcome: None,
                },
            )
            .unwrap();
        }
        assert!(matches!(
            evaluate_workspace_gc_protection(&pending_path, WORKSPACE),
            WorkspaceGcProtectionDecision::BlockedUnknown { .. }
        ));

        // Tampered sessions.favorited drift -> BlockedUnknown.
        {
            let conn = Connection::open(&safe_path).unwrap();
            conn.execute("UPDATE sessions SET favorited=1 WHERE id='s1'", [])
                .unwrap();
        }
        assert!(matches!(
            evaluate_workspace_gc_protection(&safe_path, WORKSPACE),
            WorkspaceGcProtectionDecision::BlockedUnknown { .. }
        ));
    }

    #[test]
    fn manual_delete_allows_favorites_enforces_close_first_and_checked_revisions_and_hides_tombstone(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("manual-del.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        store
            .insert_session(session_doc("fav-del", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "fav-del".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        store
            .insert_session(session_doc(
                "running-1",
                CREATED,
                "running",
                RECENT_ACTIVITY,
            ))
            .unwrap();

        // Close-first gate: live runtime or non-finalized session rejected.
        assert!(matches!(
            begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "fav-del".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 1,
                    runtime_active: true,
                    now: NOW_ISO.into(),
                    worktree_outcome: None,
                }
            ),
            Err(StoreError::Conflict)
        ));
        assert!(matches!(
            begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "running-1".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 0,
                    runtime_active: false,
                    now: NOW_ISO.into(),
                    worktree_outcome: None,
                }
            ),
            Err(StoreError::Conflict)
        ));

        // Wrong createdAt, stale metadata revision, and stale organization revision rejected.
        for (created, meta_rev, org_rev) in [
            ("2025-01-01T00:00:00Z", "1", 1),
            (CREATED, "0", 1),
            (CREATED, "1", 0),
        ] {
            assert!(matches!(
                begin_manual_delete(
                    &mut store,
                    ManualDeleteRequest {
                        id: "fav-del".into(),
                        created_at: created.into(),
                        expected_metadata_revision: meta_rev.into(),
                        expected_organization_revision: org_rev,
                        runtime_active: false,
                        now: NOW_ISO.into(),
                        worktree_outcome: None,
                    }
                ),
                Err(StoreError::Conflict)
            ));
        }

        // Explicit manual Delete of a finalized Favorite succeeds and tombstones immediately.
        let admitted = begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "fav-del".into(),
                created_at: CREATED.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: NOW_ISO.into(),
                worktree_outcome: None,
            },
        )
        .unwrap();
        assert!(admitted.was_favorited);
        assert_eq!(admitted.progress, DELETE_PROGRESS_WORKTREE_SETTLED);
        assert_eq!(admitted.preserved_worktree_notice, None);

        // Tombstone is hidden from organization lookups, favorites, and FTS5 search.
        assert_eq!(
            store.read_organization_row("fav-del", CREATED).unwrap(),
            OrganizationLookup::SessionMissing
        );
        assert_eq!(
            store
                .read_effective_organization("fav-del", CREATED, false)
                .unwrap(),
            EffectiveOrganizationLookup::SessionMissing
        );
        assert!(store.list_favorites(10, None).unwrap().rows.is_empty());
        let fts_hits: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM metadata_search WHERE id = 'fav-del'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts_hits, 0);
        let pending = list_pending_deletions(&store, 10).unwrap();
        assert_eq!(
            pending,
            vec![PendingDeletionJob {
                id: "fav-del".into(),
                created_at: CREATED.into(),
                progress: DELETE_PROGRESS_WORKTREE_SETTLED,
            }]
        );
    }

    #[test]
    fn manual_delete_enforces_managed_worktree_custody_settlement_and_preserves_dirty_or_failed_notices(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("manual-del-wt.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        for id in ["wt-dirty", "wt-failed", "wt-clean"] {
            store
                .insert_session(session_doc(id, CREATED, "ended", OLD_ACTIVITY))
                .unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: id.into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: OLD_ACTIVITY.into(),
                    intent: OrganizationMutationIntent::AttachManagedWorktree {
                        worktree: sample_worktree(id, ManagedWorktreeCleanupStatus::Active),
                    },
                })
                .unwrap();
        }

        // Omitting worktree outcome or claiming NoManagedWorktree on an active worktree fails.
        for bad_outcome in [None, Some(ManualDeleteWorktreeOutcome::NoManagedWorktree)] {
            assert!(matches!(
                begin_manual_delete(
                    &mut store,
                    ManualDeleteRequest {
                        id: "wt-dirty".into(),
                        created_at: CREATED.into(),
                        expected_metadata_revision: "1".into(),
                        expected_organization_revision: 1,
                        runtime_active: false,
                        now: NOW_ISO.into(),
                        worktree_outcome: bad_outcome,
                    }
                ),
                Err(StoreError::Invalid(_))
            ));
        }

        // PreservedDirty with mismatched root or empty notice is rejected.
        for (root, notice) in [
            ("/wrong/path", "uncommitted changes"),
            ("/work/trees/wt-dirty", ""),
        ] {
            assert!(matches!(
                begin_manual_delete(
                    &mut store,
                    ManualDeleteRequest {
                        id: "wt-dirty".into(),
                        created_at: CREATED.into(),
                        expected_metadata_revision: "1".into(),
                        expected_organization_revision: 1,
                        runtime_active: false,
                        now: NOW_ISO.into(),
                        worktree_outcome: Some(ManualDeleteWorktreeOutcome::PreservedDirty {
                            preserved_root: root.into(),
                            notice: notice.into(),
                        }),
                    }
                ),
                Err(StoreError::Invalid(_))
            ));
        }

        // Valid PreservedDirty, PreservedRemovalFailed, and RemovedClean settle properly.
        let dirty_adm = begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "wt-dirty".into(),
                created_at: CREATED.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: NOW_ISO.into(),
                worktree_outcome: Some(ManualDeleteWorktreeOutcome::PreservedDirty {
                    preserved_root: "/work/trees/wt-dirty".into(),
                    notice: "Preserved dirty worktree at /work/trees/wt-dirty".into(),
                }),
            },
        )
        .unwrap();
        assert_eq!(
            dirty_adm.preserved_worktree_notice.as_deref(),
            Some("Preserved dirty worktree at /work/trees/wt-dirty")
        );

        let failed_adm = begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "wt-failed".into(),
                created_at: CREATED.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: NOW_ISO.into(),
                worktree_outcome: Some(ManualDeleteWorktreeOutcome::PreservedRemovalFailed {
                    preserved_root: "/work/trees/wt-failed".into(),
                    notice: "git worktree remove failed; preserved /work/trees/wt-failed".into(),
                }),
            },
        )
        .unwrap();
        assert_eq!(
            failed_adm.preserved_worktree_notice.as_deref(),
            Some("git worktree remove failed; preserved /work/trees/wt-failed")
        );

        let clean_adm = begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "wt-clean".into(),
                created_at: CREATED.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: NOW_ISO.into(),
                worktree_outcome: Some(ManualDeleteWorktreeOutcome::RemovedClean),
            },
        )
        .unwrap();
        assert_eq!(clean_adm.preserved_worktree_notice, None);

        // Verify persisted cleanup statuses on tombstoned organization rows before completion.
        let dirty_org = decode_organization_row_on_conn(store.conn(), "wt-dirty", CREATED)
            .unwrap()
            .unwrap();
        assert_eq!(
            dirty_org.managed_worktree.as_ref().unwrap().cleanup_status,
            ManagedWorktreeCleanupStatus::RetainedDirty
        );
        let clean_org = decode_organization_row_on_conn(store.conn(), "wt-clean", CREATED)
            .unwrap()
            .unwrap();
        assert_eq!(
            clean_org.managed_worktree.as_ref().unwrap().cleanup_status,
            ManagedWorktreeCleanupStatus::Removed
        );
    }

    #[test]
    fn manual_delete_tombstone_settlement_retries_idempotently_and_never_touches_reused_identity() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("settle.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        store
            .insert_session(session_doc("reuse-me", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "reuse-me".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ACTIVITY.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "reuse-me".into(),
                created_at: CREATED.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: NOW_ISO.into(),
                worktree_outcome: None,
            },
        )
        .unwrap();

        // Premature completion before external payloads & recommendations settle fails cleanly.
        assert!(matches!(
            complete_manual_delete(&mut store, "reuse-me", CREATED),
            Err(StoreError::Conflict)
        ));

        // Idempotent monotonic progress updates succeed across retries.
        let p1 = advance_manual_delete_progress(
            &mut store,
            "reuse-me",
            CREATED,
            DELETE_PROGRESS_EXTERNAL_PAYLOADS,
        )
        .unwrap();
        assert_eq!(
            p1,
            DELETE_PROGRESS_WORKTREE_SETTLED | DELETE_PROGRESS_EXTERNAL_PAYLOADS
        );
        let p1_retry = advance_manual_delete_progress(
            &mut store,
            "reuse-me",
            CREATED,
            DELETE_PROGRESS_EXTERNAL_PAYLOADS,
        )
        .unwrap();
        assert_eq!(p1_retry, p1);

        // Wrong createdAt cannot advance progress.
        assert!(matches!(
            advance_manual_delete_progress(
                &mut store,
                "reuse-me",
                "2026-04-01T00:00:00Z",
                DELETE_PROGRESS_RECOMMENDATIONS,
            ),
            Err(StoreError::Conflict)
        ));

        // Still cannot complete until recommendations stage settles.
        assert!(matches!(
            complete_manual_delete(&mut store, "reuse-me", CREATED),
            Err(StoreError::Conflict)
        ));

        let p2 = advance_manual_delete_progress(
            &mut store,
            "reuse-me",
            CREATED,
            DELETE_PROGRESS_RECOMMENDATIONS,
        )
        .unwrap();
        assert_eq!(p2, DELETE_PROGRESS_ALL_REQUIRED);

        // Now completion deletes the tombstoned session and cascades organization + deletion_jobs.
        complete_manual_delete(&mut store, "reuse-me", CREATED).unwrap();
        assert!(list_pending_deletions(&store, 10).unwrap().is_empty());
        let remaining_orgs: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM organization WHERE id = 'reuse-me'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining_orgs, 0);

        // Reusing the same session ID with a new createdAt cannot be touched by stale retries.
        let reused_created = "2026-04-01T00:00:00Z";
        store
            .insert_session(session_doc("reuse-me", reused_created, "running", NOW_ISO))
            .unwrap();
        assert!(matches!(
            advance_manual_delete_progress(
                &mut store,
                "reuse-me",
                CREATED,
                DELETE_PROGRESS_RECOMMENDATIONS,
            ),
            Err(StoreError::Conflict)
        ));
        assert!(matches!(
            complete_manual_delete(&mut store, "reuse-me", CREATED),
            Err(StoreError::Conflict)
        ));
        assert_eq!(
            store
                .read_organization_row("reuse-me", reused_created)
                .unwrap(),
            OrganizationLookup::ProvenAbsent
        );
    }

    #[test]
    fn transfer_fences_protect_workspace_gc_and_exclude_sessions_from_stage1a_and_stage2() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("fenced.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        // Closed expired session + archived expired session.
        store
            .insert_session(session_doc("closed-fenced", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .insert_session(session_doc("arch-fenced", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store
            .apply_organization_mutation(crate::session_store::org_parity::OrganizationMutation {
                id: "arch-fenced".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: OLD_ARCHIVED.into(),
                intent: crate::session_store::org_parity::OrganizationMutationIntent::Archive {
                    cleanup: None,
                },
            })
            .unwrap();

        store
            .import_legacy_transfer_fence("closed-fenced", "succ-1")
            .unwrap();
        store
            .import_legacy_transfer_fence("arch-fenced", "succ-2")
            .unwrap();

        let policy = SchemaV3RetentionPolicy {
            applied: true,
            auto_archive_after_days: 7,
            delete_archived_after_days: 7,
        };
        let now = DateTime::parse_from_rfc3339(NOW_ISO)
            .unwrap()
            .with_timezone(&Utc);
        let live = BTreeSet::new();

        let stage1a = classify_stage1a_auto_archive(&store, policy, now, &live).unwrap();
        assert!(stage1a.direct_candidates.is_empty());
        assert!(stage1a.deferred_worktree_candidates.is_empty());

        let stage2 = classify_stage2_auto_delete(&store, policy, now, &live).unwrap();
        assert!(stage2.candidates.is_empty());
        drop(store);

        // Workspace GC protection reports protected_transfer_fence_count.
        assert_eq!(
            evaluate_workspace_gc_protection(&db_path, WORKSPACE),
            WorkspaceGcProtectionDecision::Protected {
                favorited_count: 0,
                archived_count: 1,
                protected_worktree_count: 0,
                protected_transfer_fence_count: 2,
            }
        );

        // Even with zero favorites, zero archived, and zero worktrees, a single fence protects GC.
        let db_only_fence = dir.path().join("only-fence.sqlite");
        let mut store2 = SchemaV3ParityStore::create(&db_only_fence, WORKSPACE).unwrap();
        store2
            .insert_session(session_doc("only-fenced", CREATED, "ended", OLD_ACTIVITY))
            .unwrap();
        store2
            .import_legacy_transfer_fence("only-fenced", "only-fenced")
            .unwrap();

        // Fenced sessions must be rejected before tombstoning or mutating organization state,
        // so `deletion_jobs` never strands an uncompletable job against `ON DELETE RESTRICT`.
        assert!(matches!(
            begin_manual_delete(
                &mut store2,
                ManualDeleteRequest {
                    id: "only-fenced".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 0,
                    runtime_active: false,
                    now: NOW_ISO.into(),
                    worktree_outcome: None,
                },
            ),
            Err(StoreError::Conflict)
        ));
        assert!(list_pending_deletions(&store2, 10).unwrap().is_empty());
        let deleted_flag: i64 = store2
            .conn()
            .query_row(
                "SELECT deleted FROM sessions WHERE id = 'only-fenced'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(deleted_flag, 0);

        assert!(matches!(
            store2.apply_organization_mutation(
                crate::session_store::org_parity::OrganizationMutation {
                    id: "only-fenced".into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: NOW_ISO.into(),
                    intent: crate::session_store::org_parity::OrganizationMutationIntent::Archive {
                        cleanup: None,
                    },
                },
            ),
            Err(StoreError::Conflict)
        ));
        drop(store2);

        // Database::organize must also reject fenced sessions with Conflict.
        let mut db = crate::session_store::Database::open(&db_only_fence, WORKSPACE).unwrap();
        assert!(matches!(
            db.organize("only-fenced", CREATED, "0", "archived"),
            Err(StoreError::Conflict)
        ));
        drop(db);

        assert_eq!(
            evaluate_workspace_gc_protection(&db_only_fence, WORKSPACE),
            WorkspaceGcProtectionDecision::Protected {
                favorited_count: 0,
                archived_count: 0,
                protected_worktree_count: 0,
                protected_transfer_fence_count: 1,
            }
        );
    }

    #[test]
    fn inspect_sqlite_workspace_worktree_conflict_checks_origin_fallback_v3_v4_and_fails_closed() {
        use crate::session_archive::ManagedWorktreeRecord;
        use crate::session_store::activation::{
            ACTIVATION_MARKER_FILE, ACTIVATION_MARKER_TMP_FILE, FINAL_DATABASE_FILE,
            RESTORE_FENCE_FILE, SESSION_STORE_DIR,
        };
        use crate::workspace_runtime::{workspace_hash, write_origin_file_if_absent};

        let tmp = tempfile::tempdir().unwrap();
        let target_wt = tmp.path().join("worktrees/shared-wt");
        std::fs::create_dir_all(&target_wt).unwrap();
        let target_wt_canon = std::fs::canonicalize(&target_wt).unwrap();
        let other_wt = tmp.path().join("worktrees/other-wt");
        std::fs::create_dir_all(&other_wt).unwrap();
        let other_wt_canon = std::fs::canonicalize(&other_wt).unwrap();

        let ws_dir = tmp.path().join("repo-sibling");
        std::fs::create_dir_all(&ws_dir).unwrap();
        let ws_canon = std::fs::canonicalize(&ws_dir).unwrap();
        let ws_str = ws_canon.to_str().unwrap();
        let hash = workspace_hash(&ws_canon);

        let make_sibling = |name: &str, schema_v3: bool, with_origin: bool| -> PathBuf {
            let meta_dir = tmp.path().join(name).join(&hash);
            let store_dir = meta_dir.join(SESSION_STORE_DIR);
            std::fs::create_dir_all(&store_dir).unwrap();
            let db_path = store_dir.join(FINAL_DATABASE_FILE);
            let import_digest = "c".repeat(64);
            let (epoch, schema_version) = if schema_v3 {
                super::super::org_parity::create_legacy_schema_v3_fixture(&db_path, ws_str);
                let conn = Connection::open(&db_path).unwrap();
                conn.execute(
                    "UPDATE store_header SET import_digest = ?1 WHERE singleton = 1",
                    [&import_digest],
                )
                .unwrap();
                let epoch: String = conn
                    .query_row(
                        "SELECT epoch FROM store_header WHERE singleton = 1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                (epoch, 3_i64)
            } else {
                let mut store = SchemaV3ParityStore::create(&db_path, ws_str).unwrap();
                store.set_import_digest(&import_digest).unwrap();
                (store.header_snapshot().unwrap().epoch, 4_i64)
            };
            let marker = serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": schema_version,
                "workspace": ws_str,
                "epoch": epoch,
                "importDigest": import_digest,
                "activatedAt": NOW_ISO
            });
            std::fs::write(
                meta_dir.join(ACTIVATION_MARKER_FILE),
                serde_json::to_vec(&marker).unwrap(),
            )
            .unwrap();
            if with_origin {
                write_origin_file_if_absent(&meta_dir, &ws_canon);
            }
            meta_dir
        };

        // 1. Clean sibling v4 with origin.json -> false; clean sibling v3 without origin.json -> false.
        let clean_v4 = make_sibling("clean-v4", false, true);
        assert!(!inspect_sqlite_workspace_worktree_conflict(
            &clean_v4,
            Some(ws_str),
            &target_wt_canon
        )
        .unwrap());
        let clean_v3_no_origin = make_sibling("clean-v3-no-origin", true, false);
        assert!(!inspect_sqlite_workspace_worktree_conflict(
            &clean_v3_no_origin,
            None,
            &target_wt_canon
        )
        .unwrap());
        // Read-only check must not create sidecars.
        assert!(!clean_v3_no_origin
            .join(SESSION_STORE_DIR)
            .join("v1.sqlite-shm")
            .exists());

        // 2. Sibling with active managed_worktree matching target_wt -> true; non-matching -> false; Removed -> false.
        let active_v4 = make_sibling("active-v4", false, false);
        {
            let mut store = SchemaV3ParityStore::open(
                &active_v4.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE),
                ws_str,
            )
            .unwrap();
            let mut doc = session_doc("s-wt", CREATED, "ended", NOW_ISO);
            doc["workspace"] = serde_json::json!(ws_str);
            store.insert_session(doc).unwrap();
            store
                .apply_organization_mutation(
                    crate::session_store::org_parity::OrganizationMutation {
                        id: "s-wt".into(),
                        created_at: CREATED.into(),
                        expected_revision: 0,
                        now: NOW_ISO.into(),
                        intent: crate::session_store::org_parity::OrganizationMutationIntent::AttachManagedWorktree {
                            worktree: ManagedWorktreeRecord {
                                root: target_wt_canon.to_str().unwrap().into(),
                                common_dir: "/repo/.git".into(),
                                branch: "feat/a".into(),
                                base_ref: "main".into(),
                                cleanup_status: ManagedWorktreeCleanupStatus::Active,
                                cleanup_note: None,
                                hook_note: None,
                                managed_hook_files: Vec::new(),
                            },
                        },
                    },
                )
                .unwrap();
        }
        assert!(
            inspect_sqlite_workspace_worktree_conflict(&active_v4, None, &target_wt_canon).unwrap()
        );
        assert!(
            !inspect_sqlite_workspace_worktree_conflict(&active_v4, None, &other_wt_canon).unwrap()
        );

        // Mark Removed -> no longer conflicts.
        {
            let mut store = SchemaV3ParityStore::open(
                &active_v4.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE),
                ws_str,
            )
            .unwrap();
            store
                .apply_organization_mutation(
                    crate::session_store::org_parity::OrganizationMutation {
                        id: "s-wt".into(),
                        created_at: CREATED.into(),
                        expected_revision: 1,
                        now: NOW_ISO.into(),
                        intent: crate::session_store::org_parity::OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                            cleanup_status: ManagedWorktreeCleanupStatus::Removed,
                            cleanup_note: None,
                        },
                    },
                )
                .unwrap();
        }
        assert!(
            !inspect_sqlite_workspace_worktree_conflict(&active_v4, None, &target_wt_canon)
                .unwrap()
        );

        // 3. Fail-closed conditions: restore-fence.json, format.json.tmp, missing format.json,
        //    WAL sidecar, corrupt DB, pending deletion_jobs, tombstoned session.
        let fenced = make_sibling("fail-fence", false, true);
        std::fs::write(fenced.join(RESTORE_FENCE_FILE), b"{}").unwrap();
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&fenced, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        let marker_tmp = make_sibling("fail-marker-tmp", false, true);
        std::fs::write(marker_tmp.join(ACTIVATION_MARKER_TMP_FILE), b"{}").unwrap();
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&marker_tmp, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        let missing_marker = make_sibling("fail-no-marker", false, true);
        std::fs::remove_file(missing_marker.join(ACTIVATION_MARKER_FILE)).unwrap();
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&missing_marker, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        let with_wal = make_sibling("fail-wal", false, true);
        std::fs::write(with_wal.join(SESSION_STORE_DIR).join("v1.sqlite-wal"), b"x").unwrap();
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&with_wal, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        let corrupt_db = make_sibling("fail-corrupt", false, true);
        std::fs::write(
            corrupt_db.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE),
            b"not-a-sqlite-db",
        )
        .unwrap();
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&corrupt_db, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        let pending_del = make_sibling("fail-pending-del", false, true);
        {
            let mut store = SchemaV3ParityStore::open(
                &pending_del
                    .join(SESSION_STORE_DIR)
                    .join(FINAL_DATABASE_FILE),
                ws_str,
            )
            .unwrap();
            let mut doc = session_doc("s-del", CREATED, "ended", NOW_ISO);
            doc["workspace"] = serde_json::json!(ws_str);
            store.insert_session(doc).unwrap();
            begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "s-del".into(),
                    created_at: CREATED.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 0,
                    runtime_active: false,
                    now: NOW_ISO.into(),
                    worktree_outcome: None,
                },
            )
            .unwrap();
        }
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&pending_del, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        // Tombstoned session (deleted = 1 with zero deletion_jobs) fails closed.
        let tombstoned_ws = make_sibling("fail-tombstone", false, true);
        {
            let mut store = SchemaV3ParityStore::open(
                &tombstoned_ws
                    .join(SESSION_STORE_DIR)
                    .join(FINAL_DATABASE_FILE),
                ws_str,
            )
            .unwrap();
            let mut doc = session_doc("s-tomb", CREATED, "ended", NOW_ISO);
            doc["workspace"] = serde_json::json!(ws_str);
            store.insert_session(doc).unwrap();
            store
                .conn()
                .execute("UPDATE sessions SET deleted = 1 WHERE id = 's-tomb'", [])
                .unwrap();
        }
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&tombstoned_ws, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        // Corrupt managed_worktree JSON fails closed.
        let corrupt_wt = make_sibling("fail-corrupt-wt", false, true);
        {
            let mut store = SchemaV3ParityStore::open(
                &corrupt_wt.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE),
                ws_str,
            )
            .unwrap();
            let mut doc = session_doc("s-bad-wt", CREATED, "ended", NOW_ISO);
            doc["workspace"] = serde_json::json!(ws_str);
            store.insert_session(doc).unwrap();
            store
                .conn()
                .execute(
                    "INSERT INTO organization (id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree)
                     VALUES ('s-bad-wt', ?1, 'closed', '1', ?2, 0, NULL, NULL, '{\"broken\":true}')",
                    rusqlite::params![CREATED, NOW_ISO],
                )
                .unwrap();
        }
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&corrupt_wt, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        // Orphan organization row (with FK off) fails closed.
        let orphan_org = make_sibling("fail-orphan-org", false, true);
        {
            let conn =
                Connection::open(orphan_org.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE))
                    .unwrap();
            conn.execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO organization (id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree)
                 VALUES ('ghost', '{CREATED}', 'closed', '1', '{NOW_ISO}', 0, NULL, NULL, '{{\"root\":\"/x\",\"commonDir\":\"/y\",\"branch\":\"b\",\"baseRef\":\"main\",\"cleanupStatus\":\"active\",\"managedHookFiles\":[]}}');"
            ))
            .unwrap();
        }
        assert_eq!(
            inspect_sqlite_workspace_worktree_conflict(&orphan_org, None, &target_wt_canon)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );

        // Symlinked origin.json fails closed (never follows symlinks).
        #[cfg(unix)]
        {
            let symlink_origin = make_sibling("fail-symlink-origin", false, false);
            let outside_origin = tmp.path().join("outside-origin.json");
            std::fs::write(
                &outside_origin,
                serde_json::to_vec(&serde_json::json!({ "canonical_path": ws_canon })).unwrap(),
            )
            .unwrap();
            std::os::unix::fs::symlink(&outside_origin, symlink_origin.join("origin.json"))
                .unwrap();
            assert_eq!(
                inspect_sqlite_workspace_worktree_conflict(&symlink_origin, None, &target_wt_canon)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
}
