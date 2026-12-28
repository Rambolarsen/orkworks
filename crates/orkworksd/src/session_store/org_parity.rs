//! Private ordinary schema 3 organization parity (ADR 0103 / ADR 0124 Slices 1-2).
//!
//! Fresh private unlinked staging format reserving schema 2 for ADR 0106's
//! linked profile. No production consumers, in-place v1 SQL upgrades, live
//! migration, or automatic retention wiring belong in these offline slices.

use super::{
    bump_generation, canonical, persist, recorded_state, Database, OpeningIdentity, Result,
    StoreError, APP_ID,
};
use crate::metadata::session_transactions::RevisionedSession;
use crate::session_archive::{
    decode_organization_record_bytes, encode_normalized_v2_record_bytes, is_valid_session_id,
    ManagedWorktreeCleanupStatus, ManagedWorktreeProjection, ManagedWorktreeRecord,
    OrganizationCodecError, OrganizationRecord, SessionState,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

pub(super) const ORDINARY_ORG_PARITY_SCHEMA_V3: i64 = 3;
pub(crate) const ORDINARY_ORG_PARITY_SCHEMA_VERSION: i64 = 4;

const REQUIRED_TRANSFER_FENCES_COLUMNS: [&str; 5] = [
    "canonical_root",
    "fenced_at",
    "owner_session_id",
    "role",
    "session_id",
];

const REQUIRED_ORGANIZATION_COLUMNS: [&str; 9] = [
    "archived_at",
    "changed_at",
    "choice",
    "created_at",
    "favorited",
    "id",
    "managed_worktree",
    "restored_at",
    "revision",
];

const REQUIRED_SESSIONS_COLUMNS: [&str; 18] = [
    "branch",
    "created_at",
    "deleted",
    "favorited",
    "harness",
    "id",
    "metadata",
    "model",
    "native_id",
    "outcome",
    "recency",
    "repository",
    "retention_at",
    "revision",
    "search_rowid",
    "state",
    "summary",
    "title",
];

pub(super) const SCHEMA_V3: &str = r#"
CREATE TABLE store_header (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1), schema_version INTEGER NOT NULL,
 workspace TEXT NOT NULL, epoch TEXT NOT NULL, generation INTEGER NOT NULL CHECK(generation>=0),
 import_digest TEXT
) STRICT;
CREATE TABLE sessions (
 id TEXT PRIMARY KEY, created_at TEXT NOT NULL, revision TEXT NOT NULL,
 search_rowid INTEGER NOT NULL UNIQUE CHECK(search_rowid>0), retention_at INTEGER,
 metadata TEXT NOT NULL CHECK(length(CAST(metadata AS BLOB))<=1048576 AND json_valid(metadata)),
 state TEXT NOT NULL, harness TEXT NOT NULL, model TEXT NOT NULL,
 repository TEXT, branch TEXT, native_id TEXT, outcome TEXT,
 recency INTEGER NOT NULL, title TEXT NOT NULL, summary TEXT,
 favorited INTEGER NOT NULL DEFAULT 0 CHECK(favorited IN (0,1)),
 deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)), UNIQUE(id,created_at)
) STRICT;
CREATE INDEX history_state ON sessions(deleted,state,recency DESC,id DESC,search_rowid);
CREATE INDEX history_all ON sessions(deleted,recency DESC,id DESC,state,search_rowid);
CREATE INDEX history_favorites ON sessions(deleted,favorited,recency DESC,id DESC);
CREATE INDEX history_harness ON sessions(deleted,state,harness,recency DESC,id DESC,search_rowid);
CREATE INDEX session_native ON sessions(harness,native_id);
CREATE INDEX retention_candidates ON sessions(deleted,state,retention_at,id);
CREATE TABLE organization (
 id TEXT PRIMARY KEY,
 created_at TEXT NOT NULL,
 choice TEXT NOT NULL CHECK(choice IN ('closed','archived')),
 revision TEXT NOT NULL,
 changed_at TEXT NOT NULL,
 favorited INTEGER NOT NULL CHECK(favorited IN (0,1)),
 archived_at TEXT,
 restored_at TEXT,
 managed_worktree TEXT CHECK(managed_worktree IS NULL OR json_valid(managed_worktree)),
 FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
) STRICT;
CREATE VIRTUAL TABLE metadata_search USING fts5(id UNINDEXED,title,summary,repository,branch,native_id,tokenize='unicode61');
-- Removes the words of a deleted row from the index at once.
INSERT INTO metadata_search(metadata_search,rank) VALUES('secure-delete',1);
CREATE TABLE deletion_jobs (
 id TEXT PRIMARY KEY, created_at TEXT NOT NULL, progress INTEGER NOT NULL CHECK(progress BETWEEN 0 AND 255),
 FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
) STRICT;
"#;

pub(super) const SCHEMA_V4_TRANSFER_FENCES_DDL: &str = r#"
CREATE TABLE transfer_fences (
 session_id TEXT PRIMARY KEY,
 owner_session_id TEXT NOT NULL,
 role TEXT NOT NULL CHECK(role IN ('predecessor','successor')),
 canonical_root TEXT CHECK(canonical_root IS NULL OR length(CAST(canonical_root AS BLOB)) BETWEEN 1 AND 4096),
 fenced_at TEXT,
 FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE RESTRICT
) STRICT;
CREATE INDEX transfer_fences_owner ON transfer_fences(owner_session_id);
"#;

pub(super) const SCHEMA_V4: &str = r#"
CREATE TABLE store_header (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1), schema_version INTEGER NOT NULL,
 workspace TEXT NOT NULL, epoch TEXT NOT NULL, generation INTEGER NOT NULL CHECK(generation>=0),
 import_digest TEXT
) STRICT;
CREATE TABLE sessions (
 id TEXT PRIMARY KEY, created_at TEXT NOT NULL, revision TEXT NOT NULL,
 search_rowid INTEGER NOT NULL UNIQUE CHECK(search_rowid>0), retention_at INTEGER,
 metadata TEXT NOT NULL CHECK(length(CAST(metadata AS BLOB))<=1048576 AND json_valid(metadata)),
 state TEXT NOT NULL, harness TEXT NOT NULL, model TEXT NOT NULL,
 repository TEXT, branch TEXT, native_id TEXT, outcome TEXT,
 recency INTEGER NOT NULL, title TEXT NOT NULL, summary TEXT,
 favorited INTEGER NOT NULL DEFAULT 0 CHECK(favorited IN (0,1)),
 deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)), UNIQUE(id,created_at)
) STRICT;
CREATE INDEX history_state ON sessions(deleted,state,recency DESC,id DESC,search_rowid);
CREATE INDEX history_all ON sessions(deleted,recency DESC,id DESC,state,search_rowid);
CREATE INDEX history_favorites ON sessions(deleted,favorited,recency DESC,id DESC);
CREATE INDEX history_harness ON sessions(deleted,state,harness,recency DESC,id DESC,search_rowid);
CREATE INDEX session_native ON sessions(harness,native_id);
CREATE INDEX retention_candidates ON sessions(deleted,state,retention_at,id);
CREATE TABLE organization (
 id TEXT PRIMARY KEY,
 created_at TEXT NOT NULL,
 choice TEXT NOT NULL CHECK(choice IN ('closed','archived')),
 revision TEXT NOT NULL,
 changed_at TEXT NOT NULL,
 favorited INTEGER NOT NULL CHECK(favorited IN (0,1)),
 archived_at TEXT,
 restored_at TEXT,
 managed_worktree TEXT CHECK(managed_worktree IS NULL OR json_valid(managed_worktree)),
 FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
) STRICT;
CREATE VIRTUAL TABLE metadata_search USING fts5(id UNINDEXED,title,summary,repository,branch,native_id,tokenize='unicode61');
-- Removes the words of a deleted row from the index at once.
INSERT INTO metadata_search(metadata_search,rank) VALUES('secure-delete',1);
CREATE TABLE deletion_jobs (
 id TEXT PRIMARY KEY, created_at TEXT NOT NULL, progress INTEGER NOT NULL CHECK(progress BETWEEN 0 AND 255),
 FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
) STRICT;
CREATE TABLE transfer_fences (
 session_id TEXT PRIMARY KEY,
 owner_session_id TEXT NOT NULL,
 role TEXT NOT NULL CHECK(role IN ('predecessor','successor')),
 canonical_root TEXT CHECK(canonical_root IS NULL OR length(CAST(canonical_root AS BLOB)) BETWEEN 1 AND 4096),
 fenced_at TEXT,
 FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE RESTRICT
) STRICT;
CREATE INDEX transfer_fences_owner ON transfer_fences(owner_session_id);
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TransferFenceRole {
    Predecessor,
    Successor,
}

impl TransferFenceRole {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Predecessor => "predecessor",
            Self::Successor => "successor",
        }
    }

    pub(crate) fn from_str(value: &str) -> Option<Self> {
        match value {
            "predecessor" => Some(Self::Predecessor),
            "successor" => Some(Self::Successor),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TransferFenceRecord {
    pub(crate) session_id: String,
    pub(crate) owner_session_id: String,
    pub(crate) role: TransferFenceRole,
    pub(crate) canonical_root: Option<String>,
    pub(crate) fenced_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SchemaV3HeaderSnapshot {
    pub(super) schema_version: i64,
    pub(super) workspace: String,
    pub(super) epoch: String,
    pub(super) generation: i64,
    pub(super) import_digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OrganizationLookup {
    Present(OrganizationRecord),
    ProvenAbsent,
    SessionMissing,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum OrganizationMutationIntent {
    Archive {
        cleanup: Option<(ManagedWorktreeCleanupStatus, Option<String>)>,
    },
    Restore,
    SetFavorited {
        favorited: bool,
    },
    AttachManagedWorktree {
        worktree: ManagedWorktreeRecord,
    },
    UpdateManagedWorktreeCleanup {
        cleanup_status: ManagedWorktreeCleanupStatus,
        cleanup_note: Option<String>,
    },
    UpdateManagedWorktreeHooks {
        worktree: ManagedWorktreeRecord,
    },
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct SqlWorktreeTransferAdmission {
    pub(crate) predecessor_id: String,
    pub(crate) predecessor_created_at: String,
    pub(crate) expected_predecessor_organization_revision: u64,
    pub(crate) expected_predecessor_managed_worktree: Option<ManagedWorktreeRecord>,
    pub(crate) canonical_root: String,
    pub(crate) successor_document: serde_json::Value,
    pub(crate) successor_managed_worktree: Option<ManagedWorktreeRecord>,
    pub(crate) fenced_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct OrganizationMutation {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) expected_revision: u64,
    pub(crate) now: String,
    pub(crate) intent: OrganizationMutationIntent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectiveOrganizationView {
    pub(crate) proven_absent: bool,
    pub(crate) effective_state: SessionState,
    pub(crate) stored_choice: Option<SessionState>,
    pub(crate) revision: u64,
    pub(crate) favorited: bool,
    pub(crate) effective_archived_at: Option<String>,
    pub(crate) stored_archived_at: Option<String>,
    pub(crate) restored_at: Option<String>,
    pub(crate) changed_at: Option<String>,
    pub(crate) managed_worktree_projection: Option<ManagedWorktreeProjection>,
    pub(crate) managed_worktree_custody: Option<ManagedWorktreeRecord>,
    pub(crate) transfer_blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EffectiveOrganizationLookup {
    Known(EffectiveOrganizationView),
    SessionMissing,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FavoriteSummaryRow {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) stored_choice: SessionState,
    pub(crate) indexed_state: String,
    pub(crate) organization_revision: String,
    pub(crate) favorited: bool,
    pub(crate) recency: i64,
    pub(crate) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) managed_worktree: Option<ManagedWorktreeProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FavoritesPage {
    pub(crate) rows: Vec<FavoriteSummaryRow>,
    pub(crate) has_more: bool,
    pub(crate) generation: i64,
}

pub(crate) fn checked_next_revision(current: u64) -> Result<u64> {
    current
        .checked_add(1)
        .ok_or_else(|| StoreError::Invalid("organization revision exhausted".into()))
}

fn map_codec_error(err: OrganizationCodecError) -> StoreError {
    match err {
        OrganizationCodecError::Invalid => {
            StoreError::Invalid("invalid organization record".into())
        }
        OrganizationCodecError::TooLarge => StoreError::TooLarge,
    }
}

fn parse_canonical_revision(text: &str) -> Option<u64> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|&rev| rev > 0)
}

pub(super) fn is_valid_rfc3339_timestamp(value: &str) -> bool {
    !value.is_empty()
        && !value.chars().any(char::is_control)
        && chrono::DateTime::parse_from_rfc3339(value).is_ok()
}

fn validate_managed_worktree(wt: &ManagedWorktreeRecord) -> bool {
    let required_non_empty = [
        wt.root.as_str(),
        wt.common_dir.as_str(),
        wt.branch.as_str(),
        wt.base_ref.as_str(),
    ];
    if required_non_empty
        .iter()
        .any(|s| s.is_empty() || s.chars().any(char::is_control))
    {
        return false;
    }
    if wt.cleanup_note.as_deref().is_some_and(|s| {
        s.chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }) || wt.hook_note.as_deref().is_some_and(|s| {
        s.chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }) {
        return false;
    }
    !wt.managed_hook_files.iter().any(|hook| {
        hook.relative_path.is_empty()
            || hook.relative_path.chars().any(char::is_control)
            || hook.sha256.is_empty()
            || hook.sha256.chars().any(char::is_control)
    })
}

pub(super) fn validate_record_for_schema_v3(record: &OrganizationRecord) -> Result<Option<String>> {
    if !is_valid_session_id(&record.session_id)
        || record.created_at.is_empty()
        || record.revision == 0
        || record.state == SessionState::Active
    {
        return Err(StoreError::Invalid("invalid organization record".into()));
    }
    if !is_valid_rfc3339_timestamp(&record.changed_at)
        || record
            .archived_at
            .as_deref()
            .is_some_and(|ts| !is_valid_rfc3339_timestamp(ts))
        || record
            .restored_at
            .as_deref()
            .is_some_and(|ts| !is_valid_rfc3339_timestamp(ts))
    {
        return Err(StoreError::Invalid(
            "invalid organization timestamp evidence".into(),
        ));
    }
    let worktree_json = match record.managed_worktree.as_ref() {
        Some(wt) => {
            if !validate_managed_worktree(wt) {
                return Err(StoreError::Invalid(
                    "invalid managed worktree record".into(),
                ));
            }
            Some(serde_json::to_string(wt)?)
        }
        None => None,
    };
    let _normalized_bytes = encode_normalized_v2_record_bytes(record).map_err(map_codec_error)?;
    Ok(worktree_json)
}

pub(super) fn choice_str(state: SessionState) -> Result<&'static str> {
    match state {
        SessionState::Closed => Ok("closed"),
        SessionState::Archived => Ok("archived"),
        SessionState::Active => Err(StoreError::Invalid(
            "active is not a stored organization choice".into(),
        )),
    }
}

const FAVORITES_FIRST_PAGE_SQL: &str =
    "SELECT s.id, s.created_at, s.state, s.recency, substr(s.title, 1, 192),
            o.created_at, o.choice, o.revision, o.changed_at,
            o.favorited, o.archived_at, o.restored_at, o.managed_worktree
     FROM sessions s
     LEFT JOIN organization o ON o.id = s.id
     WHERE s.deleted = 0 AND s.favorited = 1
     ORDER BY s.recency DESC, s.id DESC
     LIMIT ?1";

const FAVORITES_NEXT_PAGE_SQL: &str =
    "SELECT s.id, s.created_at, s.state, s.recency, substr(s.title, 1, 192),
            o.created_at, o.choice, o.revision, o.changed_at,
            o.favorited, o.archived_at, o.restored_at, o.managed_worktree
     FROM sessions s
     LEFT JOIN organization o ON o.id = s.id
     WHERE s.deleted = 0 AND s.favorited = 1
       AND (s.recency, s.id) < (?1, ?2)
     ORDER BY s.recency DESC, s.id DESC
     LIMIT ?3";

fn verify_organization_table_shape_for_version(
    conn: &Connection,
    schema_version: i64,
) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(organization)")?;
    let columns: BTreeSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<BTreeSet<_>, _>>()?;
    let expected: BTreeSet<String> = REQUIRED_ORGANIZATION_COLUMNS
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    if columns != expected {
        return Err(StoreError::Unsupported);
    }
    let mut sess_stmt = conn.prepare("PRAGMA table_info(sessions)")?;
    let session_columns: BTreeSet<String> = sess_stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<BTreeSet<_>, _>>()?;
    let expected_sessions: BTreeSet<String> = REQUIRED_SESSIONS_COLUMNS
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    if session_columns != expected_sessions {
        return Err(StoreError::Unsupported);
    }
    let mut idx_stmt = conn.prepare("PRAGMA index_list(sessions)")?;
    let indexes: BTreeSet<String> = idx_stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<BTreeSet<_>, _>>()?;
    if !indexes.contains("history_favorites") {
        return Err(StoreError::Unsupported);
    }

    let mut fence_stmt = conn.prepare("PRAGMA table_info(transfer_fences)")?;
    let fence_columns: BTreeSet<String> = fence_stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<std::result::Result<BTreeSet<_>, _>>()?;
    match schema_version {
        ORDINARY_ORG_PARITY_SCHEMA_V3 => {
            if !fence_columns.is_empty() {
                return Err(StoreError::Unsupported);
            }
        }
        ORDINARY_ORG_PARITY_SCHEMA_VERSION => {
            let expected_fences: BTreeSet<String> = REQUIRED_TRANSFER_FENCES_COLUMNS
                .iter()
                .map(|name| (*name).to_owned())
                .collect();
            if fence_columns != expected_fences {
                return Err(StoreError::Unsupported);
            }
            let mut fence_idx_stmt = conn.prepare("PRAGMA index_list(transfer_fences)")?;
            let fence_indexes: BTreeSet<String> = fence_idx_stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<std::result::Result<BTreeSet<_>, _>>()?;
            if !fence_indexes.contains("transfer_fences_owner") {
                return Err(StoreError::Unsupported);
            }
            let mut fk_stmt = conn.prepare("PRAGMA foreign_key_list(transfer_fences)")?;
            let fks: Vec<(String, String, String, String)> = fk_stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(6)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let valid_fk = fks.len() == 1
                && fks[0].0 == "sessions"
                && fks[0].1 == "session_id"
                && fks[0].2 == "id"
                && fks[0].3.eq_ignore_ascii_case("RESTRICT");
            if !valid_fk {
                return Err(StoreError::Unsupported);
            }
        }
        _ => return Err(StoreError::Unsupported),
    }
    Ok(())
}

pub(crate) fn validate_transfer_fence_record(record: &TransferFenceRecord) -> Result<()> {
    if !is_valid_session_id(&record.session_id) || !is_valid_session_id(&record.owner_session_id) {
        return Err(StoreError::Invalid(
            "invalid session identity in transfer fence".into(),
        ));
    }
    match record.role {
        TransferFenceRole::Successor if record.owner_session_id != record.session_id => {
            return Err(StoreError::Invalid(
                "successor transfer fence must own itself".into(),
            ));
        }
        TransferFenceRole::Predecessor if record.owner_session_id == record.session_id => {
            return Err(StoreError::Invalid(
                "predecessor transfer fence must name a distinct successor".into(),
            ));
        }
        _ => {}
    }
    if record.canonical_root.is_some() != record.fenced_at.is_some() {
        return Err(StoreError::Invalid(
            "transfer fence canonical_root and fenced_at must both be set or both be null".into(),
        ));
    }
    if let Some(root) = record.canonical_root.as_deref() {
        if root.is_empty() || root.len() > 4096 || root.chars().any(char::is_control) {
            return Err(StoreError::Invalid(
                "invalid canonical_root in transfer fence".into(),
            ));
        }
    }
    if let Some(fenced_at) = record.fenced_at.as_deref() {
        if !is_valid_rfc3339_timestamp(fenced_at) {
            return Err(StoreError::Invalid(
                "invalid fenced_at timestamp in transfer fence".into(),
            ));
        }
    }
    Ok(())
}

fn decode_raw_transfer_fence_row(
    session_id: String,
    owner_session_id: String,
    role_raw: String,
    canonical_root: Option<String>,
    fenced_at: Option<String>,
) -> Result<TransferFenceRecord> {
    let role = TransferFenceRole::from_str(&role_raw).ok_or(StoreError::Corrupt)?;
    let record = TransferFenceRecord {
        session_id,
        owner_session_id,
        role,
        canonical_root,
        fenced_at,
    };
    validate_transfer_fence_record(&record).map_err(|_| StoreError::Corrupt)?;
    Ok(record)
}

pub(crate) fn export_all_transfer_fences_in_tx(
    conn: &Connection,
) -> Result<Vec<TransferFenceRecord>> {
    let mut stmt = conn.prepare(
        "SELECT tf.session_id, tf.owner_session_id, tf.role, tf.canonical_root, tf.fenced_at, s.id
         FROM transfer_fences tf
         LEFT JOIN sessions s ON s.id = tf.session_id
         ORDER BY tf.session_id ASC",
    )?;
    let mut rows = stmt.query([])?;
    let mut records = Vec::new();
    while let Some(row) = rows.next()? {
        let session_id: String = row.get(0)?;
        let owner_session_id: String = row.get(1)?;
        let role_raw: String = row.get(2)?;
        let canonical_root: Option<String> = row.get(3)?;
        let fenced_at: Option<String> = row.get(4)?;
        let joined_session: Option<String> = row.get(5)?;
        if joined_session.is_none() {
            return Err(StoreError::Corrupt);
        }
        records.push(decode_raw_transfer_fence_row(
            session_id,
            owner_session_id,
            role_raw,
            canonical_root,
            fenced_at,
        )?);
    }
    Ok(records)
}

pub(crate) fn export_all_transfer_fences_on_conn(
    conn: &Connection,
) -> Result<Vec<TransferFenceRecord>> {
    let tx = conn.unchecked_transaction()?;
    let records = export_all_transfer_fences_in_tx(&tx)?;
    tx.commit()?;
    Ok(records)
}

pub(crate) fn compute_transfer_fences_digest(conn: &Connection) -> Result<(usize, String)> {
    let records = export_all_transfer_fences_on_conn(conn)?;
    let mut hasher = Sha256::new();
    hasher.update(b"orkworks-schema-4-transfer-fences-digest-v1\n");
    for record in &records {
        let line = serde_json::to_vec(&(
            &record.session_id,
            &record.owner_session_id,
            record.role.as_str(),
            record.canonical_root.as_deref(),
            record.fenced_at.as_deref(),
        ))?;
        hasher.update(&line);
        hasher.update(b"\n");
    }
    Ok((records.len(), hex::encode(hasher.finalize())))
}

pub(crate) struct SchemaV3ParityStore {
    conn: Connection,
    workspace: String,
    schema_version: i64,
    // History cursors expire on reopen even when the durable store epoch survives.
    history_cursor_instance: String,
}

pub(super) type RawOrgRow = (
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
);

pub(super) fn decode_raw_organization_row(
    id: &str,
    expected_created_at: &str,
    row: RawOrgRow,
) -> Result<OrganizationRecord> {
    let (
        stored_created_at,
        choice,
        revision_text,
        changed_at,
        favorited_raw,
        archived_at,
        restored_at,
        managed_worktree_raw,
    ) = row;
    if stored_created_at != expected_created_at {
        return Err(StoreError::Corrupt);
    }
    let state = match choice.as_str() {
        "closed" => SessionState::Closed,
        "archived" => SessionState::Archived,
        _ => return Err(StoreError::Corrupt),
    };
    let revision = parse_canonical_revision(&revision_text).ok_or(StoreError::Corrupt)?;
    let favorited = match favorited_raw {
        0 => false,
        1 => true,
        _ => return Err(StoreError::Corrupt),
    };
    if !is_valid_rfc3339_timestamp(&changed_at)
        || archived_at
            .as_deref()
            .is_some_and(|ts| !is_valid_rfc3339_timestamp(ts))
        || restored_at
            .as_deref()
            .is_some_and(|ts| !is_valid_rfc3339_timestamp(ts))
    {
        return Err(StoreError::Corrupt);
    }
    let managed_worktree = match managed_worktree_raw {
        Some(json_text) => {
            let wt: ManagedWorktreeRecord =
                serde_json::from_str(&json_text).map_err(|_| StoreError::Corrupt)?;
            if !validate_managed_worktree(&wt) {
                return Err(StoreError::Corrupt);
            }
            Some(wt)
        }
        None => None,
    };
    if !is_valid_session_id(id) || stored_created_at.is_empty() {
        return Err(StoreError::Corrupt);
    }
    let reconstructed = OrganizationRecord {
        version: 2,
        session_id: id.to_owned(),
        created_at: stored_created_at,
        state,
        favorited,
        archived_at,
        restored_at,
        managed_worktree,
        revision,
        changed_at,
    };
    // Enforce the normalized v2 4 KiB record bound without redundantly re-parsing bytes we just encoded.
    let _normalized_bytes =
        encode_normalized_v2_record_bytes(&reconstructed).map_err(|_| StoreError::Corrupt)?;
    Ok(reconstructed)
}

pub(super) fn decode_organization_row_on_conn(
    conn: &Connection,
    id: &str,
    expected_created_at: &str,
) -> Result<Option<OrganizationRecord>> {
    let row: Option<RawOrgRow> = conn
        .query_row(
            "SELECT created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree
             FROM organization WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    row.map(|raw| decode_raw_organization_row(id, expected_created_at, raw))
        .transpose()
}

pub(super) fn project_effective_organization_on_conn(
    conn: &Connection,
    id: &str,
    created_at: &str,
    recorded_lifecycle: &str,
    runtime_active: bool,
) -> Result<EffectiveOrganizationView> {
    let closed = recorded_lifecycle == "closed";
    let record = decode_organization_row_on_conn(conn, id, created_at)?;
    let proven_absent = record.is_none();
    let revision = record.as_ref().map_or(0, |r| r.revision);
    let stored_choice = record.as_ref().map(|r| r.state);
    let effective_state = if stored_choice == Some(SessionState::Archived) && !runtime_active {
        // Producer lifecycle snapshots cannot revoke sidecar organization.
        SessionState::Archived
    } else if runtime_active || !closed {
        SessionState::Active
    } else {
        stored_choice.unwrap_or(SessionState::Closed)
    };
    let favorited = record.as_ref().is_some_and(|r| r.favorited);
    let stored_archived_at = record.as_ref().and_then(|r| r.archived_at.clone());
    let effective_archived_at = if effective_state == SessionState::Archived {
        stored_archived_at.clone()
    } else {
        None
    };
    let restored_at = record.as_ref().and_then(|r| r.restored_at.clone());
    let changed_at = record.as_ref().map(|r| r.changed_at.clone());
    let managed_worktree_custody = record.and_then(|r| r.managed_worktree);
    let managed_worktree_projection = managed_worktree_custody
        .clone()
        .map(ManagedWorktreeProjection::from);
    let transfer_blocked = session_has_transfer_fence(conn, id)?;
    Ok(EffectiveOrganizationView {
        proven_absent,
        effective_state,
        stored_choice,
        revision,
        favorited,
        effective_archived_at,
        stored_archived_at,
        restored_at,
        changed_at,
        managed_worktree_projection,
        managed_worktree_custody,
        transfer_blocked,
    })
}

fn parse_recorded_lifecycle(
    metadata_json: &str,
    id: &str,
    created_at: &str,
) -> Result<&'static str> {
    let record: RevisionedSession =
        serde_json::from_str(metadata_json).map_err(|_| StoreError::Corrupt)?;
    if record.metadata.id != id || record.metadata.created_at != created_at {
        return Err(StoreError::Corrupt);
    }
    Ok(recorded_state(&record.metadata))
}

impl SchemaV3ParityStore {
    /// Creates a fresh private unlinked schema-4 store. Never overwrites an existing file.
    pub(crate) fn create(path: &Path, workspace: &str) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        drop(file);
        let init = (|| -> Result<Connection> {
            let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            Database::configure(&conn)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA_V4)?;
            tx.execute(
                "INSERT INTO store_header VALUES (1, ?1, ?2, ?3, 0, NULL)",
                rusqlite::params![
                    ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                    workspace,
                    uuid::Uuid::new_v4().to_string()
                ],
            )?;
            tx.pragma_update(None, "application_id", APP_ID)?;
            tx.pragma_update(None, "user_version", ORDINARY_ORG_PARITY_SCHEMA_VERSION)?;
            tx.commit()?;
            Ok(conn)
        })();
        match init {
            Ok(conn) => Ok(Self {
                conn,
                workspace: workspace.to_owned(),
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                history_cursor_instance: uuid::Uuid::new_v4().to_string(),
            }),
            Err(err) => {
                let _ = std::fs::remove_file(path);
                Err(err)
            }
        }
    }

    /// Opens an existing schema-4 store. Never recreates missing files, and refuses v1,
    /// reserved linked schema 2, legacy schema 3, unknown versions, mismatched headers,
    /// or missing parity columns/indexes/FKs.
    pub(crate) fn open(path: &Path, workspace: &str) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        Self::validate_opened_connection(&conn, workspace)?;
        Database::configure(&conn)?;
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    /// Opens an existing schema-4 store strictly read-only without modifying journal mode,
    /// file bytes, or creating WAL/SHM sidecars.
    pub(super) fn open_read_only(path: &Path, workspace: &str) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.pragma_update(None, "query_only", "ON")?;
        Self::validate_opened_connection(&conn, workspace)?;
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    /// Opens an existing schema-3 or schema-4 store strictly read-only for offline backup,
    /// upgrade, and sibling worktree inspection without mutating bytes.
    pub(super) fn open_read_only_accepting_v3_or_v4(path: &Path, workspace: &str) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.pragma_update(None, "query_only", "ON")?;
        let schema_version = Self::validate_opened_connection_accepting_v3_or_v4(&conn, workspace)?;
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    fn open_immutable_connection(path: &Path) -> Result<Connection> {
        let raw = path
            .to_str()
            .ok_or_else(|| StoreError::Invalid("non-UTF-8 sqlite path".into()))?;
        let mut encoded = String::with_capacity(raw.len() + 24);
        encoded.push_str("file:");
        #[cfg(windows)]
        let path_str = {
            if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
                format!("//{}", unc.replace('\\', "/"))
            } else {
                let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(raw);
                let normalized = trimmed.replace('\\', "/");
                if !normalized.starts_with('/') {
                    encoded.push('/');
                }
                normalized
            }
        };
        #[cfg(not(windows))]
        let path_str = raw;
        for ch in path_str.chars() {
            match ch {
                '%' => encoded.push_str("%25"),
                '?' => encoded.push_str("%3F"),
                '#' => encoded.push_str("%23"),
                _ => encoded.push(ch),
            }
        }
        encoded.push_str("?immutable=1");
        let conn = Connection::open_with_flags(
            encoded,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(conn)
    }

    /// Opens a closed schema-4 store file via SQLite `immutable=1` URI mode so inert backup
    /// validation never creates `-shm`/`-wal` sidecars or mutates the bundle directory.
    pub(super) fn open_read_only_immutable(path: &Path, workspace: &str) -> Result<Self> {
        let conn = Self::open_immutable_connection(path)?;
        Self::validate_opened_connection(&conn, workspace)?;
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    /// Opens a closed schema-3 or schema-4 store file via SQLite `immutable=1` URI mode for
    /// offline dual-version backup validation, restore verification, and inspection.
    pub(super) fn open_read_only_immutable_accepting_v3_or_v4(
        path: &Path,
        workspace: &str,
    ) -> Result<Self> {
        let conn = Self::open_immutable_connection(path)?;
        let schema_version = Self::validate_opened_connection_accepting_v3_or_v4(&conn, workspace)?;
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    pub(super) fn validate_opened_connection(conn: &Connection, workspace: &str) -> Result<()> {
        let version = Self::validate_opened_connection_accepting_v3_or_v4(conn, workspace)?;
        if version != ORDINARY_ORG_PARITY_SCHEMA_VERSION {
            return Err(StoreError::Unsupported);
        }
        Ok(())
    }

    pub(super) fn validate_opened_connection_accepting_v3_or_v4(
        conn: &Connection,
        workspace: &str,
    ) -> Result<i64> {
        conn.busy_timeout(Duration::from_millis(100))?;
        let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let user_version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let supported_version = matches!(
            user_version,
            ORDINARY_ORG_PARITY_SCHEMA_V3 | ORDINARY_ORG_PARITY_SCHEMA_VERSION
        );
        if app != APP_ID || !supported_version {
            return Err(StoreError::Unsupported);
        }
        let (schema_version, stored_workspace, epoch, generation): (i64, String, String, i64) =
            conn.query_row(
                "SELECT schema_version,workspace,epoch,generation FROM store_header WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        if schema_version != user_version {
            return Err(StoreError::Unsupported);
        }
        if stored_workspace != workspace {
            return Err(StoreError::Conflict);
        }
        if generation < 0
            || uuid::Uuid::parse_str(&epoch)
                .map_err(|_| StoreError::Corrupt)?
                .to_string()
                != epoch
        {
            return Err(StoreError::Corrupt);
        }
        let integrity: String = conn.pragma_query_value(None, "quick_check", |r| r.get(0))?;
        if integrity != "ok" {
            return Err(StoreError::Corrupt);
        }
        verify_organization_table_shape_for_version(conn, schema_version)?;
        Ok(schema_version)
    }

    pub(super) fn conn(&self) -> &Connection {
        &self.conn
    }

    pub(super) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub(super) fn history_cursor_instance(&self) -> &str {
        &self.history_cursor_instance
    }

    pub(super) fn header_snapshot(&self) -> Result<SchemaV3HeaderSnapshot> {
        let (schema_version, workspace, epoch, generation, import_digest): (
            i64,
            String,
            String,
            i64,
            Option<String>,
        ) = self.conn.query_row(
            "SELECT schema_version,workspace,epoch,generation,import_digest FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if schema_version != self.schema_version {
            return Err(StoreError::Unsupported);
        }
        if workspace != self.workspace {
            return Err(StoreError::Conflict);
        }
        if generation < 0
            || uuid::Uuid::parse_str(&epoch)
                .map_err(|_| StoreError::Corrupt)?
                .to_string()
                != epoch
        {
            return Err(StoreError::Corrupt);
        }
        Ok(SchemaV3HeaderSnapshot {
            schema_version,
            workspace,
            epoch,
            generation,
            import_digest,
        })
    }

    pub(super) fn set_import_digest(&mut self, digest: &str) -> Result<()> {
        if digest.is_empty() || digest.chars().any(char::is_control) {
            return Err(StoreError::Invalid("invalid import digest".into()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE store_header SET import_digest=?1 WHERE singleton=1 AND import_digest IS NULL",
            [digest],
        )?;
        if updated != 1 {
            return Err(StoreError::Conflict);
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads every row, so only import, backup and restore may call it.
    pub(super) fn session_identities(&self) -> Result<Vec<(String, String)>> {
        let tx = self.conn.unchecked_transaction()?;
        let mut stmt =
            tx.prepare("SELECT id, created_at FROM sessions WHERE deleted=0 ORDER BY id ASC")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        tx.commit()?;
        Ok(rows)
    }

    /// Reads every row, so only import, backup and restore may call it.
    pub(super) fn total_session_and_deletion_job_counts(&self) -> Result<(usize, usize)> {
        let tx = self.conn.unchecked_transaction()?;
        let total_sessions: i64 =
            tx.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
        let deletion_jobs: i64 =
            tx.query_row("SELECT COUNT(*) FROM deletion_jobs", [], |r| r.get(0))?;
        tx.commit()?;
        let total_sessions = usize::try_from(total_sessions).map_err(|_| StoreError::Corrupt)?;
        let deletion_jobs = usize::try_from(deletion_jobs).map_err(|_| StoreError::Corrupt)?;
        Ok((total_sessions, deletion_jobs))
    }

    /// Streams every row in `sessions` (including tombstoned rows) and validates that its
    /// canonical `metadata` JSON deserializes as a `RevisionedSession` matching the indexed
    /// identity (`id`, `created_at`) and canonical `revision`.
    pub(super) fn validate_all_canonical_sessions(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let mut stmt = tx.prepare(
            "SELECT id, created_at, revision, metadata, deleted FROM sessions ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let created_at: String = row.get(1)?;
            let revision: String = row.get(2)?;
            let metadata: String = row.get(3)?;
            let deleted: i64 = row.get(4)?;
            if !(deleted == 0 || deleted == 1)
                || !is_valid_session_id(&id)
                || created_at.is_empty()
                || created_at.len() > 256
                || metadata.len() > super::MAX_RECORD
            {
                return Err(StoreError::Corrupt);
            }
            let parsed: RevisionedSession =
                serde_json::from_str(&metadata).map_err(|_| StoreError::Corrupt)?;
            if parsed.metadata.id != id
                || parsed.metadata.created_at != created_at
                || String::from(parsed.revision) != revision
            {
                return Err(StoreError::Corrupt);
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    /// Streams every row in `deletion_jobs` and validates its binding to an exact
    /// tombstoned (`deleted = 1`) closed session plus valid progress stage bits,
    /// matching `org_parity_protection::list_pending_deletions` and
    /// `deletion_recovery::{cleanup_status, pending_deletions, deletion_record}`.
    pub(super) fn validate_all_deletion_jobs(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let mut stmt = tx.prepare(
            "SELECT j.id, j.created_at, j.progress, s.deleted, s.metadata
             FROM deletion_jobs j
             LEFT JOIN sessions s ON s.id = j.id AND s.created_at = j.created_at
             ORDER BY j.id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let created_at: String = row.get(1)?;
            let progress_raw: i64 = row.get(2)?;
            let deleted: Option<i64> = row.get(3)?;
            let metadata: Option<String> = row.get(4)?;
            let progress = u8::try_from(progress_raw).map_err(|_| StoreError::Corrupt)?;
            if deleted != Some(1)
                || !is_valid_session_id(&id)
                || created_at.is_empty()
                || created_at.len() > 256
                || (progress & !super::org_parity_protection::DELETE_PROGRESS_ALL_REQUIRED) != 0
            {
                return Err(StoreError::Corrupt);
            }
            let Some(metadata_json) = metadata else {
                return Err(StoreError::Corrupt);
            };
            if metadata_json.len() > super::MAX_RECORD {
                return Err(StoreError::Corrupt);
            }
            let parsed: RevisionedSession =
                serde_json::from_str(&metadata_json).map_err(|_| StoreError::Corrupt)?;
            if parsed.metadata.id != id
                || parsed.metadata.created_at != created_at
                || super::recorded_state(&parsed.metadata) != "closed"
            {
                return Err(StoreError::Corrupt);
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    /// Reads every row, so only import, backup and restore may call it.
    pub(super) fn export_all_organization_rows(&self) -> Result<Vec<OrganizationRecord>> {
        let tx = self.conn.unchecked_transaction()?;
        let drifted_favs: i64 = tx.query_row(
            "SELECT COUNT(*) FROM sessions s
             LEFT JOIN organization o ON o.id = s.id
             WHERE s.favorited = 1 AND (o.id IS NULL OR o.favorited != 1)",
            [],
            |r| r.get(0),
        )?;
        if drifted_favs > 0 {
            return Err(StoreError::Corrupt);
        }
        let mut stmt = tx.prepare(
            "SELECT o.id, s.created_at, s.favorited,
                    o.created_at, o.choice, o.revision, o.changed_at,
                    o.favorited, o.archived_at, o.restored_at, o.managed_worktree
             FROM organization o
             LEFT JOIN sessions s ON s.id = o.id
             ORDER BY o.id ASC",
        )?;
        type ExportRow = (
            String,
            Option<String>,
            Option<i64>,
            String,
            String,
            String,
            String,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let raw_rows: Vec<ExportRow> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        tx.commit()?;

        let mut records = Vec::with_capacity(raw_rows.len());
        for (
            id,
            session_created_at,
            session_favorited,
            o_created_at,
            o_choice,
            o_revision,
            o_changed_at,
            o_favorited,
            o_archived_at,
            o_restored_at,
            o_managed_worktree,
        ) in raw_rows
        {
            let (Some(session_created_at), Some(session_favorited)) =
                (session_created_at, session_favorited)
            else {
                return Err(StoreError::Corrupt);
            };
            if session_favorited != o_favorited {
                return Err(StoreError::Corrupt);
            }
            let record = decode_raw_organization_row(
                &id,
                &session_created_at,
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
            )?;
            records.push(record);
        }
        Ok(records)
    }

    pub(super) fn export_all_transfer_fences(&self) -> Result<Vec<TransferFenceRecord>> {
        export_all_transfer_fences_on_conn(&self.conn)
    }

    /// Imports one legacy `session-state/<id>.handover` marker into schema-4 `transfer_fences`.
    /// Legacy markers only recorded `owner_session_id`, so `canonical_root` and `fenced_at` are
    /// stored as `NULL`. Bumps `store_header.generation` by 1 per imported fence.
    pub(crate) fn import_legacy_transfer_fence(
        &mut self,
        session_id: &str,
        owner_session_id: &str,
    ) -> Result<TransferFenceRecord> {
        let role = if owner_session_id == session_id {
            TransferFenceRole::Successor
        } else {
            TransferFenceRole::Predecessor
        };
        let record = TransferFenceRecord {
            session_id: session_id.to_owned(),
            owner_session_id: owner_session_id.to_owned(),
            role,
            canonical_root: None,
            fenced_at: None,
        };
        validate_transfer_fence_record(&record)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let session_exists = tx
            .query_row(
                "SELECT 1 FROM sessions WHERE id=?1 AND deleted=0",
                [&record.session_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if !session_exists {
            return Err(StoreError::Conflict);
        }
        let fence_exists = tx
            .query_row(
                "SELECT 1 FROM transfer_fences WHERE session_id=?1",
                [&record.session_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if fence_exists {
            return Err(StoreError::Conflict);
        }
        tx.execute(
            "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
             VALUES (?1, ?2, ?3, NULL, NULL)",
            rusqlite::params![
                record.session_id,
                record.owner_session_id,
                record.role.as_str()
            ],
        )?;
        bump_generation(&tx)?;
        tx.commit()?;
        Ok(record)
    }

    /// Explicitly upgrades a closed, validated schema-3 store in-place to schema 4
    /// inside a single `IMMEDIATE` transaction. Never invoked automatically on startup.
    pub(super) fn upgrade_schema_v3_to_v4(
        path: &Path,
        workspace: &str,
    ) -> Result<SchemaV3HeaderSnapshot> {
        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let version = Self::validate_opened_connection_accepting_v3_or_v4(&conn, workspace)?;
        if version != ORDINARY_ORG_PARITY_SCHEMA_V3 {
            return Err(StoreError::Unsupported);
        }
        Database::configure(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let user_version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if user_version != ORDINARY_ORG_PARITY_SCHEMA_V3 {
            return Err(StoreError::Unsupported);
        }
        tx.execute_batch(SCHEMA_V4_TRANSFER_FENCES_DDL)?;
        let updated = tx.execute(
            "UPDATE store_header
             SET schema_version = ?1
             WHERE singleton = 1 AND schema_version = ?2",
            rusqlite::params![
                ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                ORDINARY_ORG_PARITY_SCHEMA_V3
            ],
        )?;
        if updated != 1 {
            return Err(StoreError::Conflict);
        }
        bump_generation(&tx)?;
        tx.pragma_update(None, "user_version", ORDINARY_ORG_PARITY_SCHEMA_VERSION)?;
        tx.commit()?;

        Self::validate_opened_connection(&conn, workspace)?;
        let store = Self {
            conn,
            workspace: workspace.to_owned(),
            schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
        };
        store.header_snapshot()
    }

    pub(super) fn vacuum_snapshot_into(&self, dest: &Path) -> Result<()> {
        if dest.exists() {
            return Err(StoreError::Conflict);
        }
        let dest_str = dest.to_str().ok_or_else(|| {
            StoreError::Invalid("backup snapshot path must be valid UTF-8".into())
        })?;
        let query_only: i64 = self
            .conn
            .pragma_query_value(None, "query_only", |r| r.get(0))?;
        if query_only != 0 {
            let source_path =
                self.conn.path().filter(|p| !p.is_empty()).ok_or_else(|| {
                    StoreError::Invalid("source database path unavailable".into())
                })?;
            let ro_conn =
                Connection::open_with_flags(source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            ro_conn.busy_timeout(Duration::from_millis(100))?;
            ro_conn.execute("VACUUM INTO ?1", [dest_str])?;
        } else {
            self.conn.execute("VACUUM INTO ?1", [dest_str])?;
        }
        Ok(())
    }

    pub(crate) fn opening_identity(&self) -> Result<OpeningIdentity> {
        let (schema, workspace, epoch, generation): (i64, String, String, i64) = self
            .conn
            .query_row(
            "SELECT schema_version,workspace,epoch,generation FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        if schema != ORDINARY_ORG_PARITY_SCHEMA_VERSION {
            return Err(StoreError::Unsupported);
        }
        if workspace != self.workspace {
            return Err(StoreError::Conflict);
        }
        if generation < 0
            || uuid::Uuid::parse_str(&epoch)
                .map_err(|_| StoreError::Corrupt)?
                .to_string()
                != epoch
        {
            return Err(StoreError::Corrupt);
        }
        Ok(OpeningIdentity { epoch })
    }

    pub(crate) fn insert_session(&mut self, document: serde_json::Value) -> Result<()> {
        let (document, record) = canonical(document)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx
            .query_row(
                "SELECT 1 FROM sessions WHERE id=?1",
                [&record.metadata.id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some()
        {
            return Err(StoreError::Conflict);
        }
        persist(&tx, &document, &record)?;
        bump_generation(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Imports raw legacy v1 or v2 organization JSON bytes into schema 3 without mutating the
    /// source bytes. Validates creation association, RFC 3339 timestamps, and normalized 4 KiB
    /// v2 size bounds before inserting.
    pub(crate) fn import_legacy_organization_bytes(
        &mut self,
        expected_id: &str,
        expected_created_at: &str,
        raw_bytes: &[u8],
    ) -> Result<OrganizationRecord> {
        let record =
            decode_organization_record_bytes(raw_bytes, expected_id).map_err(map_codec_error)?;
        if record.created_at != expected_created_at {
            return Err(StoreError::Conflict);
        }
        let worktree_json = validate_record_for_schema_v3(&record)?;
        let choice = choice_str(record.state)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::insert_organization_row_tx(&tx, &record, choice, worktree_json.as_deref())?;
        tx.commit()?;
        Ok(record)
    }

    /// Creates the first organization row from proven absence (`revision 0 -> 1`).
    /// Fails with `StoreError::Conflict` if `revision != 1`, if the session creation does not
    /// exist, or if an organization row already exists (stale absent expectation).
    pub(crate) fn insert_initial_organization_from_absence(
        &mut self,
        record: &OrganizationRecord,
    ) -> Result<()> {
        if record.revision != 1 {
            return Err(StoreError::Conflict);
        }
        let worktree_json = validate_record_for_schema_v3(record)?;
        let choice = choice_str(record.state)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::insert_organization_row_tx(&tx, record, choice, worktree_json.as_deref())?;
        tx.commit()?;
        Ok(())
    }

    fn insert_organization_row_tx(
        tx: &rusqlite::Transaction<'_>,
        record: &OrganizationRecord,
        choice: &str,
        worktree_json: Option<&str>,
    ) -> Result<()> {
        let session_exists = tx
            .query_row(
                "SELECT 1 FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
                rusqlite::params![record.session_id, record.created_at],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if !session_exists {
            return Err(StoreError::Conflict);
        }
        let org_exists = tx
            .query_row(
                "SELECT 1 FROM organization WHERE id=?1",
                [&record.session_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if org_exists {
            return Err(StoreError::Conflict);
        }
        tx.execute(
            "INSERT INTO organization (id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                record.session_id,
                record.created_at,
                choice,
                record.revision.to_string(),
                record.changed_at,
                i64::from(record.favorited),
                record.archived_at,
                record.restored_at,
                worktree_json,
            ],
        )?;
        if record.state == SessionState::Archived {
            tx.execute(
                "UPDATE sessions SET state='archived', favorited=?3 WHERE id=?1 AND created_at=?2",
                rusqlite::params![
                    record.session_id,
                    record.created_at,
                    i64::from(record.favorited)
                ],
            )?;
        } else {
            tx.execute(
                "UPDATE sessions SET favorited=?3 WHERE id=?1 AND created_at=?2",
                rusqlite::params![
                    record.session_id,
                    record.created_at,
                    i64::from(record.favorited)
                ],
            )?;
        }
        bump_generation(tx)?;
        Ok(())
    }

    /// Reads and validates the exact organization row for `(id, created_at)`.
    /// Distinguishes `Present`, `ProvenAbsent` (existing session with no row), and
    /// `SessionMissing`; tampered or invalid stored rows always return `StoreError::Corrupt`.
    pub(crate) fn read_organization_row(
        &self,
        id: &str,
        created_at: &str,
    ) -> Result<OrganizationLookup> {
        if !is_valid_session_id(id) || created_at.is_empty() {
            return Err(StoreError::Invalid("invalid session identity".into()));
        }
        let _budget = super::queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let session_exists = tx
            .query_row(
                "SELECT 1 FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
                rusqlite::params![id, created_at],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if !session_exists {
            tx.commit()?;
            return Ok(OrganizationLookup::SessionMissing);
        }
        let lookup = match decode_organization_row_on_conn(&tx, id, created_at)? {
            Some(record) => OrganizationLookup::Present(record),
            None => OrganizationLookup::ProvenAbsent,
        };
        tx.commit()?;
        Ok(lookup)
    }

    /// Updates persisted session metadata for an existing non-deleted creation without
    /// modifying `organization`. Mirrors `persist()` so an `Archived` organization choice
    /// remains durable even across producer lifecycle regressions.
    pub(crate) fn upsert_session_metadata(&mut self, document: serde_json::Value) -> Result<()> {
        let (document, record) = canonical(document)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
                rusqlite::params![record.metadata.id, record.metadata.created_at],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(StoreError::Conflict);
        }
        persist(&tx, &document, &record)?;
        bump_generation(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Applies one typed organization mutation inside a single short `IMMEDIATE` transaction.
    /// Enforces exact creation identity, checked expected revision, finalized-state gates,
    /// `u64` revision exhaustion, and 4 KiB normalized v2 limits with zero partial effects.
    pub(crate) fn apply_organization_mutation(
        &mut self,
        mutation: OrganizationMutation,
    ) -> Result<OrganizationRecord> {
        apply_organization_mutation_on_conn(&mut self.conn, mutation)
    }

    /// Projects canonical stored organization state together with runtime-derived effective
    /// state and bounded managed-worktree UI fields (matching `OrganizationStore::read_details`).
    pub(crate) fn read_effective_organization(
        &self,
        id: &str,
        created_at: &str,
        runtime_active: bool,
    ) -> Result<EffectiveOrganizationLookup> {
        read_effective_organization_on_conn(&self.conn, id, created_at, runtime_active)
    }

    /// Bounded cross-state Favorites query (`1..=100` rows, ordered by `recency DESC, id DESC`).
    /// Validates every returned organization row and fails closed with `StoreError::Corrupt`
    /// rather than skipping tampered rows; never exposes raw worktree custody fields.
    pub(crate) fn list_favorites(
        &self,
        limit: usize,
        after: Option<(i64, &str)>,
    ) -> Result<FavoritesPage> {
        if limit == 0 || limit > 100 {
            return Err(StoreError::Invalid(
                "favorites page limit out of range".into(),
            ));
        }
        if let Some((_, after_id)) = after {
            if !is_valid_session_id(after_id) {
                return Err(StoreError::Invalid("invalid favorites cursor id".into()));
            }
        }
        let _budget = super::queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let generation: i64 = tx.query_row(
            "SELECT generation FROM store_header WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        let fetch_limit = (limit + 1) as i64;
        type JoinedFavoriteRow = (
            String,
            String,
            String,
            i64,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let raw_rows: Vec<JoinedFavoriteRow> = match after {
            None => {
                let mut stmt = tx.prepare(FAVORITES_FIRST_PAGE_SQL)?;
                let mapped = stmt.query_map([fetch_limit], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                    ))
                })?;
                mapped.collect::<std::result::Result<Vec<_>, _>>()?
            }
            Some((after_recency, after_id)) => {
                let mut stmt = tx.prepare(FAVORITES_NEXT_PAGE_SQL)?;
                let mapped = stmt.query_map(
                    rusqlite::params![after_recency, after_id, fetch_limit],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                            r.get(7)?,
                            r.get(8)?,
                            r.get(9)?,
                            r.get(10)?,
                            r.get(11)?,
                            r.get(12)?,
                        ))
                    },
                )?;
                mapped.collect::<std::result::Result<Vec<_>, _>>()?
            }
        };
        tx.commit()?;

        let has_more = raw_rows.len() > limit;
        let mut rows = Vec::with_capacity(raw_rows.len().min(limit));
        for (
            id,
            created_at,
            indexed_state,
            recency,
            title,
            o_created_at,
            o_choice,
            o_revision,
            o_changed_at,
            o_favorited,
            o_archived_at,
            o_restored_at,
            o_managed_worktree,
        ) in raw_rows.into_iter().take(limit)
        {
            if !matches!(
                indexed_state.as_str(),
                "active" | "closed" | "archived" | "unknown"
            ) {
                return Err(StoreError::Corrupt);
            }
            let (
                Some(o_created_at),
                Some(o_choice),
                Some(o_revision),
                Some(o_changed_at),
                Some(o_favorited),
            ) = (
                o_created_at,
                o_choice,
                o_revision,
                o_changed_at,
                o_favorited,
            )
            else {
                return Err(StoreError::Corrupt);
            };
            let org = decode_raw_organization_row(
                &id,
                &created_at,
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
            )?;
            if !org.favorited {
                return Err(StoreError::Corrupt);
            }
            rows.push(FavoriteSummaryRow {
                id,
                created_at,
                stored_choice: org.state,
                indexed_state,
                organization_revision: org.revision.to_string(),
                favorited: true,
                recency,
                title,
                managed_worktree: org.managed_worktree.map(ManagedWorktreeProjection::from),
            });
        }
        Ok(FavoritesPage {
            rows,
            has_more,
            generation,
        })
    }
}

pub(super) fn apply_organization_mutation_on_conn(
    conn: &mut Connection,
    mutation: OrganizationMutation,
) -> Result<OrganizationRecord> {
    if !is_valid_session_id(&mutation.id)
        || mutation.created_at.is_empty()
        || !is_valid_rfc3339_timestamp(&mutation.now)
    {
        return Err(StoreError::Invalid(
            "invalid organization mutation request".into(),
        ));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let next_record = apply_organization_mutation_in(&tx, mutation)?;
    bump_generation(&tx)?;
    tx.commit()?;
    Ok(next_record)
}

pub(super) fn session_has_transfer_fence(conn: &Connection, session_id: &str) -> Result<bool> {
    Ok(session_transfer_fence_role(conn, session_id)?.is_some())
}

pub(super) fn session_transfer_fence_role(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<TransferFenceRole>> {
    let role: Option<String> = conn
        .query_row(
            "SELECT role FROM transfer_fences WHERE session_id=?1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    match role {
        None => Ok(None),
        Some(raw) => Ok(Some(
            TransferFenceRole::from_str(&raw).ok_or(StoreError::Corrupt)?,
        )),
    }
}

fn normalized_worktree_path(path: &Path) -> std::path::PathBuf {
    crate::session_location::canonical_git_path(path).unwrap_or_else(|_| {
        path.to_str()
            .map(|raw| {
                std::path::PathBuf::from(crate::session_location::normalize_windows_path(raw))
            })
            .unwrap_or_else(|| path.to_path_buf())
    })
}

pub(super) fn has_competing_managed_worktree_in_tx(
    tx: &rusqlite::Transaction<'_>,
    exclude_session_id: &str,
    canonical_root: &Path,
) -> Result<bool> {
    let normalized_target_root = normalized_worktree_path(canonical_root);
    let mut stmt = tx.prepare(
        "SELECT o.id, s.created_at,
                o.created_at, o.choice, o.revision, o.changed_at,
                o.favorited, o.archived_at, o.restored_at, o.managed_worktree
         FROM organization o
         LEFT JOIN sessions s ON s.id = o.id
         WHERE o.id != ?1 AND o.managed_worktree IS NOT NULL",
    )?;
    let mut rows = stmt.query([exclude_session_id])?;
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
                let normalized_other = normalized_worktree_path(Path::new(&wt.root));
                let raw_normalized = std::path::PathBuf::from(
                    crate::session_location::normalize_windows_path(&wt.root),
                );
                if normalized_other == normalized_target_root
                    || raw_normalized == normalized_target_root
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Checks whether another active (non-closed, non-deleted) session in this
/// workspace holds a `worktreeBinding.root` matching `canonical_root`.
/// Serializes against concurrent live `AgentPatch` worktree-binding commits on
/// the single SQLite writer even before they mirror into `state.sessions`.
fn has_competing_active_worktree_binding_in_tx(
    conn: &Connection,
    exclude_session_id: &str,
    canonical_root: &Path,
) -> Result<bool> {
    let normalized_target_root = normalized_worktree_path(canonical_root);
    let mut stmt = conn.prepare(
        "SELECT json_extract(metadata, '$.worktreeBinding.root')
         FROM sessions
         WHERE deleted = 0 AND state = 'active' AND id != ?1",
    )?;
    let mut rows = stmt.query([exclude_session_id])?;
    while let Some(row) = rows.next()? {
        if let Some(root) = row.get::<_, Option<String>>(0)? {
            let normalized_other = normalized_worktree_path(Path::new(&root));
            let raw_normalized =
                std::path::PathBuf::from(crate::session_location::normalize_windows_path(&root));
            if normalized_other == normalized_target_root
                || raw_normalized == normalized_target_root
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl Database {
    pub(super) fn has_competing_managed_worktree(
        &self,
        exclude_session_id: &str,
        canonical_root: &Path,
    ) -> Result<bool> {
        if !exclude_session_id.is_empty() && !is_valid_session_id(exclude_session_id) {
            return Err(StoreError::Invalid("invalid session id".into()));
        }
        let _budget = super::queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let found = has_competing_managed_worktree_in_tx(&tx, exclude_session_id, canonical_root)?;
        tx.commit()?;
        Ok(found)
    }

    pub(super) fn admit_worktree_transfer(
        &mut self,
        mut params: SqlWorktreeTransferAdmission,
    ) -> Result<()> {
        if !is_valid_session_id(&params.predecessor_id)
            || params.predecessor_created_at.is_empty()
            || params.canonical_root.is_empty()
            || params.canonical_root.len() > 4096
            || !is_valid_rfc3339_timestamp(&params.fenced_at)
            || params.expected_predecessor_managed_worktree.is_some()
                != params.successor_managed_worktree.is_some()
        {
            return Err(StoreError::Invalid(
                "invalid worktree transfer admission request".into(),
            ));
        }

        let normalized_target_root = normalized_worktree_path(Path::new(&params.canonical_root));
        if let (Some(expected_wt), Some(succ_wt)) = (
            &params.expected_predecessor_managed_worktree,
            &params.successor_managed_worktree,
        ) {
            if expected_wt.cleanup_status != ManagedWorktreeCleanupStatus::Active
                || succ_wt.cleanup_status != ManagedWorktreeCleanupStatus::Active
                || normalized_worktree_path(Path::new(&expected_wt.root)) != normalized_target_root
                || normalized_worktree_path(Path::new(&succ_wt.root)) != normalized_target_root
                || expected_wt.common_dir != succ_wt.common_dir
                || expected_wt.branch != succ_wt.branch
                || expected_wt.base_ref != succ_wt.base_ref
            {
                return Err(StoreError::Conflict);
            }
        }

        params
            .successor_document
            .as_object_mut()
            .ok_or_else(|| StoreError::Invalid("metadata must be an object".into()))?
            .insert("metadataRevision".into(), serde_json::json!("1"));
        let (document, record) = canonical(params.successor_document)?;
        let to_id = record.metadata.id.clone();
        if !is_valid_session_id(&to_id) || to_id == params.predecessor_id {
            return Err(StoreError::Conflict);
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(pred_doc) = super::read_document(&tx, &params.predecessor_id, false)? else {
            return Err(StoreError::Conflict);
        };
        let pred_record: RevisionedSession = serde_json::from_value(pred_doc)?;
        if pred_record.metadata.created_at != params.predecessor_created_at
            || pred_record.metadata.workspace != self.workspace
            || pred_record.metadata.workspace != record.metadata.workspace
            || recorded_state(&pred_record.metadata) != "closed"
        {
            return Err(StoreError::Conflict);
        }
        if session_has_transfer_fence(&tx, &params.predecessor_id)? {
            return Err(StoreError::Conflict);
        }
        let pending_deletion = tx
            .query_row(
                "SELECT 1 FROM deletion_jobs WHERE id=?1",
                [&params.predecessor_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();
        if pending_deletion {
            return Err(StoreError::Conflict);
        }

        let existing_org = decode_organization_row_on_conn(
            &tx,
            &params.predecessor_id,
            &params.predecessor_created_at,
        )?;
        let current_org_rev = existing_org.as_ref().map_or(0, |r| r.revision);
        if current_org_rev != params.expected_predecessor_organization_revision
            || existing_org
                .as_ref()
                .map_or(SessionState::Closed, |r| r.state)
                != SessionState::Closed
        {
            return Err(StoreError::Conflict);
        }
        let actual_managed = existing_org
            .as_ref()
            .and_then(|r| r.managed_worktree.as_ref());
        if actual_managed != params.expected_predecessor_managed_worktree.as_ref() {
            return Err(StoreError::Conflict);
        }

        if has_competing_managed_worktree_in_tx(
            &tx,
            &params.predecessor_id,
            Path::new(&params.canonical_root),
        )? || has_competing_active_worktree_binding_in_tx(
            &tx,
            &params.predecessor_id,
            Path::new(&params.canonical_root),
        )? {
            return Err(StoreError::Conflict);
        }

        if super::session_id_occupied(&tx, &to_id)? || session_has_transfer_fence(&tx, &to_id)? {
            return Err(StoreError::Conflict);
        }

        persist(&tx, &document, &record)?;
        if let Some(worktree) = params.successor_managed_worktree {
            apply_organization_mutation_in(
                &tx,
                OrganizationMutation {
                    id: to_id.clone(),
                    created_at: record.metadata.created_at.clone(),
                    expected_revision: 0,
                    now: params.fenced_at.clone(),
                    intent: OrganizationMutationIntent::AttachManagedWorktree { worktree },
                },
            )?;
        }

        tx.execute(
            "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
             VALUES (?1, ?2, 'predecessor', ?3, ?4)",
            rusqlite::params![
                params.predecessor_id,
                to_id,
                params.canonical_root,
                params.fenced_at,
            ],
        )?;
        tx.execute(
            "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
             VALUES (?1, ?1, 'successor', ?2, ?3)",
            rusqlite::params![to_id, params.canonical_root, params.fenced_at],
        )?;

        bump_generation(&tx)?;
        tx.commit()?;
        self.record_committed_write();
        self.accepted_attention(&record.metadata);
        Ok(())
    }

    pub(super) fn finish_worktree_transfer(&mut self, successor_id: &str) -> Result<()> {
        if !is_valid_session_id(successor_id) {
            return Err(StoreError::Invalid("invalid session id".into()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute(
            "DELETE FROM transfer_fences WHERE session_id=?1 AND owner_session_id=?1 AND role='successor'",
            [successor_id],
        )?;
        if deleted != 1 {
            return Err(StoreError::Conflict);
        }
        bump_generation(&tx)?;
        tx.commit()?;
        self.record_committed_write();
        Ok(())
    }
}

/// The caller owns the transaction and the history generation.
pub(super) fn apply_organization_mutation_in(
    tx: &rusqlite::Transaction<'_>,
    mutation: OrganizationMutation,
) -> Result<OrganizationRecord> {
    match session_transfer_fence_role(tx, &mutation.id)? {
        None => {}
        Some(TransferFenceRole::Successor)
            if matches!(
                mutation.intent,
                OrganizationMutationIntent::UpdateManagedWorktreeHooks { .. }
            ) => {}
        Some(_) => return Err(StoreError::Conflict),
    }
    let metadata_json: Option<String> = tx
        .query_row(
            "SELECT metadata FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
            rusqlite::params![mutation.id, mutation.created_at],
            |r| r.get(0),
        )
        .optional()?;
    let Some(metadata_json) = metadata_json else {
        return Err(StoreError::Conflict);
    };
    let recorded_lifecycle =
        parse_recorded_lifecycle(&metadata_json, &mutation.id, &mutation.created_at)?;
    let existing = decode_organization_row_on_conn(tx, &mutation.id, &mutation.created_at)?;
    let current_revision = existing.as_ref().map_or(0, |r| r.revision);
    if current_revision != mutation.expected_revision {
        return Err(StoreError::Conflict);
    }
    let next_revision = checked_next_revision(current_revision)?;

    let next_record = match mutation.intent {
        OrganizationMutationIntent::Archive { cleanup } => {
            if recorded_lifecycle != "closed"
                || existing.as_ref().map(|r| r.state) == Some(SessionState::Archived)
            {
                return Err(StoreError::Conflict);
            }
            let mut managed_worktree = existing.as_ref().and_then(|r| r.managed_worktree.clone());
            if let Some((cleanup_status, cleanup_note)) = cleanup {
                let Some(wt) = managed_worktree.as_mut() else {
                    return Err(StoreError::Invalid(
                        "archive cleanup requires an attached managed worktree".into(),
                    ));
                };
                wt.cleanup_status = cleanup_status;
                wt.cleanup_note = cleanup_note;
            }
            OrganizationRecord {
                version: 2,
                session_id: mutation.id.clone(),
                created_at: mutation.created_at.clone(),
                state: SessionState::Archived,
                favorited: existing.as_ref().is_some_and(|r| r.favorited),
                archived_at: Some(mutation.now.clone()),
                restored_at: None,
                managed_worktree,
                revision: next_revision,
                changed_at: mutation.now,
            }
        }
        OrganizationMutationIntent::Restore => {
            if recorded_lifecycle != "closed"
                || existing.as_ref().map(|r| r.state) != Some(SessionState::Archived)
            {
                return Err(StoreError::Conflict);
            }
            let prev = existing.as_ref().ok_or(StoreError::Conflict)?;
            OrganizationRecord {
                version: 2,
                session_id: mutation.id.clone(),
                created_at: mutation.created_at.clone(),
                state: SessionState::Closed,
                favorited: prev.favorited,
                archived_at: None,
                restored_at: Some(mutation.now.clone()),
                managed_worktree: prev.managed_worktree.clone(),
                revision: next_revision,
                changed_at: mutation.now,
            }
        }
        OrganizationMutationIntent::SetFavorited { favorited } => {
            let stored_state = existing.as_ref().map_or(SessionState::Closed, |r| r.state);
            let archived_at = match stored_state {
                SessionState::Archived => {
                    if !favorited {
                        // Unfavoriting an already-Archived session grants a fresh full
                        // archived-deletion grace window (ADR 0124).
                        Some(mutation.now.clone())
                    } else {
                        existing
                            .as_ref()
                            .and_then(|r| r.archived_at.clone())
                            .or_else(|| Some(mutation.now.clone()))
                    }
                }
                SessionState::Closed | SessionState::Active => None,
            };
            OrganizationRecord {
                version: 2,
                session_id: mutation.id.clone(),
                created_at: mutation.created_at.clone(),
                state: stored_state,
                favorited,
                archived_at,
                restored_at: existing.as_ref().and_then(|r| r.restored_at.clone()),
                managed_worktree: existing.as_ref().and_then(|r| r.managed_worktree.clone()),
                revision: next_revision,
                changed_at: mutation.now,
            }
        }
        OrganizationMutationIntent::AttachManagedWorktree { worktree } => OrganizationRecord {
            version: 2,
            session_id: mutation.id.clone(),
            created_at: mutation.created_at.clone(),
            state: existing.as_ref().map_or(SessionState::Closed, |r| r.state),
            favorited: existing.as_ref().is_some_and(|r| r.favorited),
            archived_at: existing.as_ref().and_then(|r| r.archived_at.clone()),
            restored_at: existing.as_ref().and_then(|r| r.restored_at.clone()),
            managed_worktree: Some(worktree),
            revision: next_revision,
            changed_at: mutation.now,
        },
        OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
            cleanup_status,
            cleanup_note,
        } => {
            let Some(prev) = existing.as_ref() else {
                return Err(StoreError::Missing);
            };
            let Some(mut wt) = prev.managed_worktree.clone() else {
                return Err(StoreError::Missing);
            };
            wt.cleanup_status = cleanup_status;
            wt.cleanup_note = cleanup_note;
            OrganizationRecord {
                version: 2,
                session_id: mutation.id.clone(),
                created_at: mutation.created_at.clone(),
                state: prev.state,
                favorited: prev.favorited,
                archived_at: prev.archived_at.clone(),
                restored_at: prev.restored_at.clone(),
                managed_worktree: Some(wt),
                revision: next_revision,
                changed_at: mutation.now,
            }
        }
        OrganizationMutationIntent::UpdateManagedWorktreeHooks { worktree } => {
            let Some(prev) = existing.as_ref() else {
                return Err(StoreError::Missing);
            };
            let Some(prev_wt) = prev.managed_worktree.as_ref() else {
                return Err(StoreError::Missing);
            };
            if worktree.root != prev_wt.root
                || worktree.common_dir != prev_wt.common_dir
                || worktree.branch != prev_wt.branch
                || worktree.base_ref != prev_wt.base_ref
                || worktree.cleanup_status != prev_wt.cleanup_status
                || worktree.cleanup_note != prev_wt.cleanup_note
            {
                return Err(StoreError::Conflict);
            }
            OrganizationRecord {
                version: 2,
                session_id: mutation.id.clone(),
                created_at: mutation.created_at.clone(),
                state: prev.state,
                favorited: prev.favorited,
                archived_at: prev.archived_at.clone(),
                restored_at: prev.restored_at.clone(),
                managed_worktree: Some(worktree),
                revision: next_revision,
                changed_at: mutation.now,
            }
        }
    };

    let worktree_json = validate_record_for_schema_v3(&next_record)?;
    let choice = choice_str(next_record.state)?;
    if existing.is_none() {
        tx.execute(
            "INSERT INTO organization (id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                next_record.session_id,
                next_record.created_at,
                choice,
                next_record.revision.to_string(),
                next_record.changed_at,
                i64::from(next_record.favorited),
                next_record.archived_at,
                next_record.restored_at,
                worktree_json,
            ],
        )?;
    } else {
        let updated = tx.execute(
            "UPDATE organization
             SET choice=?3, revision=?4, changed_at=?5, favorited=?6, archived_at=?7, restored_at=?8, managed_worktree=?9
             WHERE id=?1 AND created_at=?2 AND revision=?10",
            rusqlite::params![
                next_record.session_id,
                next_record.created_at,
                choice,
                next_record.revision.to_string(),
                next_record.changed_at,
                i64::from(next_record.favorited),
                next_record.archived_at,
                next_record.restored_at,
                worktree_json,
                current_revision.to_string(),
            ],
        )?;
        if updated != 1 {
            return Err(StoreError::Conflict);
        }
    }

    let next_session_state = if next_record.state == SessionState::Archived {
        "archived"
    } else {
        recorded_lifecycle
    };
    tx.execute(
        "UPDATE sessions SET state=?3, favorited=?4 WHERE id=?1 AND created_at=?2",
        rusqlite::params![
            next_record.session_id,
            next_record.created_at,
            next_session_state,
            i64::from(next_record.favorited),
        ],
    )?;
    Ok(next_record)
}

pub(super) fn read_effective_organization_on_conn(
    conn: &Connection,
    id: &str,
    created_at: &str,
    runtime_active: bool,
) -> Result<EffectiveOrganizationLookup> {
    if !is_valid_session_id(id) || created_at.is_empty() {
        return Err(StoreError::Invalid("invalid session identity".into()));
    }
    let _budget = super::queries::ReadBudget::new(conn);
    let tx = conn.unchecked_transaction()?;
    let metadata_json: Option<String> = tx
        .query_row(
            "SELECT metadata FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
            rusqlite::params![id, created_at],
            |r| r.get(0),
        )
        .optional()?;
    let Some(metadata_json) = metadata_json else {
        tx.commit()?;
        return Ok(EffectiveOrganizationLookup::SessionMissing);
    };
    let recorded_lifecycle = parse_recorded_lifecycle(&metadata_json, id, created_at)?;
    let view = project_effective_organization_on_conn(
        &tx,
        id,
        created_at,
        recorded_lifecycle,
        runtime_active,
    )?;
    tx.commit()?;
    Ok(EffectiveOrganizationLookup::Known(view))
}

#[cfg(test)]
pub(super) fn create_legacy_schema_v3_fixture(path: &Path, workspace: &str) {
    let mut conn = Connection::open(path).unwrap();
    Database::configure(&conn).unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute_batch(SCHEMA_V3).unwrap();
    tx.execute(
        "INSERT INTO store_header VALUES (1, ?1, ?2, ?3, 0, NULL)",
        rusqlite::params![
            ORDINARY_ORG_PARITY_SCHEMA_V3,
            workspace,
            uuid::Uuid::new_v4().to_string()
        ],
    )
    .unwrap();
    tx.pragma_update(None, "application_id", APP_ID).unwrap();
    tx.pragma_update(None, "user_version", ORDINARY_ORG_PARITY_SCHEMA_V3)
        .unwrap();
    tx.commit().unwrap();
}

#[cfg(test)]
pub(super) fn create_legacy_schema_v1_fixture(path: &Path, workspace: &str) {
    let mut conn = Connection::open(path).unwrap();
    Database::configure(&conn).unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute_batch(
        "CREATE TABLE store_header (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            schema_version INTEGER NOT NULL,
            workspace TEXT NOT NULL,
            epoch TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK(generation>=0),
            import_digest TEXT
        ) STRICT;
        CREATE TABLE sessions (
            id TEXT PRIMARY KEY, created_at TEXT NOT NULL, revision TEXT NOT NULL,
            search_rowid INTEGER NOT NULL UNIQUE CHECK(search_rowid>0), retention_at INTEGER,
            metadata TEXT NOT NULL, state TEXT NOT NULL, harness TEXT NOT NULL,
            model TEXT NOT NULL, repository TEXT, branch TEXT, native_id TEXT,
            outcome TEXT, recency INTEGER NOT NULL, title TEXT NOT NULL, summary TEXT,
            deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)), UNIQUE(id,created_at)
        ) STRICT;
        CREATE TABLE organization (
            id TEXT PRIMARY KEY, created_at TEXT NOT NULL,
            choice TEXT NOT NULL CHECK(choice IN ('closed','archived')),
            revision TEXT NOT NULL, changed_at TEXT NOT NULL,
            FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
        ) STRICT;
        CREATE VIRTUAL TABLE metadata_search USING fts5(id UNINDEXED,title,summary,repository,branch,native_id,tokenize='unicode61');
        CREATE TABLE deletion_jobs (
            id TEXT PRIMARY KEY, created_at TEXT NOT NULL, progress INTEGER NOT NULL CHECK(progress BETWEEN 0 AND 255),
            FOREIGN KEY(id,created_at) REFERENCES sessions(id,created_at) ON DELETE CASCADE
        ) STRICT;",
    )
    .unwrap();
    tx.execute(
        "INSERT INTO store_header VALUES (1, 1, ?1, ?2, 0, NULL)",
        rusqlite::params![workspace, uuid::Uuid::new_v4().to_string()],
    )
    .unwrap();
    tx.pragma_update(None, "application_id", APP_ID).unwrap();
    tx.pragma_update(None, "user_version", 1_i64).unwrap();
    tx.commit().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_archive::{
        decode_organization_record_bytes, ManagedHookFileRecord, ManagedWorktreeCleanupStatus,
        ManagedWorktreeRecord, OrganizationStore, SessionState, MAX_RECORD_BYTES,
    };
    use rusqlite::Connection;
    use std::sync::Arc;

    const WORKSPACE: &str = "/workspace/org-parity";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const CHANGED: &str = "2026-01-02T00:00:00Z";
    const ARCHIVED: &str = "2026-01-03T00:00:00Z";
    const RESTORED: &str = "2026-01-04T00:00:00Z";

    fn session_doc(id: &str, created_at: &str, status: &str) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Parity session",
            WORKSPACE,
            status,
            created_at,
            CHANGED,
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

    /// Import, backup and restore read every row. They may take longer than the
    /// interactive limit, which once made a workspace of 100,000 sessions fail.
    #[test]
    fn whole_store_reads_have_no_interactive_time_limit() {
        const ROWS: usize = 150_000;
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            SchemaV3ParityStore::create(&dir.path().join("large.sqlite"), WORKSPACE).unwrap();
        store
            .insert_session(session_doc("first", CREATED, "ended"))
            .unwrap();
        store
            .conn
            .execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM n WHERE i<{ROWS})
                 INSERT INTO sessions
                 SELECT 'copy-'||i, created_at, revision, i, retention_at, '{{}}', state, harness,
                        model, repository, branch, native_id, outcome, recency, title, summary,
                        favorited, deleted
                 FROM n, sessions WHERE id='first';
                 INSERT INTO organization
                 SELECT id, created_at, 'closed', '1', '{CHANGED}', 0, NULL, NULL, NULL
                 FROM sessions;
                 INSERT INTO deletion_jobs SELECT id, created_at, 0 FROM sessions;"
            ))
            .unwrap();
        assert_eq!(store.session_identities().unwrap().len(), ROWS);
        assert_eq!(store.export_all_organization_rows().unwrap().len(), ROWS);
        assert_eq!(
            store.total_session_and_deletion_job_counts().unwrap(),
            (ROWS, ROWS)
        );
    }

    #[test]
    fn schema_3_and_schema_1_refuse_each_other_and_reserved_or_mismatched_versions() {
        let dir = tempfile::tempdir().unwrap();
        let v3_path = dir.path().join("v3.sqlite");
        let missing_path = dir.path().join("missing.sqlite");

        // Open never recreates a missing store.
        assert!(SchemaV3ParityStore::open(&missing_path, WORKSPACE).is_err());
        assert!(!missing_path.exists());

        // Fresh schema 3 store opens and reports a valid opening identity.
        let store = SchemaV3ParityStore::create(&v3_path, WORKSPACE).unwrap();
        let epoch = store.opening_identity().unwrap().epoch().to_owned();
        drop(store);

        // Unified Database::open succeeds on schema-3 stores and matches epoch.
        let unified = Database::open(&v3_path, WORKSPACE).unwrap();
        assert_eq!(unified.opening_identity().unwrap().epoch(), epoch);
        drop(unified);

        // Reopen succeeds with same epoch, rejects foreign workspace.
        let reopened = SchemaV3ParityStore::open(&v3_path, WORKSPACE).unwrap();
        assert_eq!(reopened.opening_identity().unwrap().epoch(), epoch);
        drop(reopened);
        assert!(matches!(
            SchemaV3ParityStore::open(&v3_path, "/foreign/workspace"),
            Err(StoreError::Conflict)
        ));

        // Both schema-3 openers refuse a legacy schema 1 DB (5-column organization, no favorited).
        let v1_path = dir.path().join("v1.sqlite");
        create_legacy_schema_v1_fixture(&v1_path, WORKSPACE);
        assert!(matches!(
            SchemaV3ParityStore::open(&v1_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
        assert!(matches!(
            Database::open(&v1_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));

        // Even if someone manually bumps user_version + store_header on a v1 DB,
        // missing parity columns in `organization` are refused by both openers.
        {
            let conn = Connection::open(&v1_path).unwrap();
            conn.pragma_update(None, "user_version", ORDINARY_ORG_PARITY_SCHEMA_VERSION)
                .unwrap();
            conn.execute(
                "UPDATE store_header SET schema_version=?1",
                [ORDINARY_ORG_PARITY_SCHEMA_VERSION],
            )
            .unwrap();
        }
        assert!(matches!(
            SchemaV3ParityStore::open(&v1_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
        assert!(matches!(
            Database::open(&v1_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));

        // Reserved linked schema 2 and unknown schema 99 are refused.
        for bad_version in [2_i64, 99_i64] {
            let bad_path = dir.path().join(format!("bad-{bad_version}.sqlite"));
            drop(SchemaV3ParityStore::create(&bad_path, WORKSPACE).unwrap());
            let conn = Connection::open(&bad_path).unwrap();
            conn.pragma_update(None, "user_version", bad_version)
                .unwrap();
            conn.execute("UPDATE store_header SET schema_version=?1", [bad_version])
                .unwrap();
            drop(conn);
            assert!(
                matches!(
                    SchemaV3ParityStore::open(&bad_path, WORKSPACE),
                    Err(StoreError::Unsupported)
                ),
                "expected Unsupported for schema version {bad_version}"
            );
        }

        // Mismatched user_version vs store_header.schema_version is refused.
        let mismatch_path = dir.path().join("mismatch.sqlite");
        drop(SchemaV3ParityStore::create(&mismatch_path, WORKSPACE).unwrap());
        {
            let conn = Connection::open(&mismatch_path).unwrap();
            conn.execute("UPDATE store_header SET schema_version=2", [])
                .unwrap();
        }
        assert!(matches!(
            SchemaV3ParityStore::open(&mismatch_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));

        // Dropping the required history_favorites index is refused on open.
        let no_idx_path = dir.path().join("no-idx.sqlite");
        drop(SchemaV3ParityStore::create(&no_idx_path, WORKSPACE).unwrap());
        {
            let conn = Connection::open(&no_idx_path).unwrap();
            conn.execute("DROP INDEX history_favorites", []).unwrap();
        }
        assert!(matches!(
            SchemaV3ParityStore::open(&no_idx_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
    }

    #[test]
    fn round_trips_legacy_v1_and_v2_records_and_all_managed_worktree_variants_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy-root");
        let legacy_state_dir = legacy_root.join("session-state");
        std::fs::create_dir_all(&legacy_state_dir).unwrap();
        let legacy_store = Arc::new(OrganizationStore::new(&legacy_root));

        let db_path = dir.path().join("v3.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        // 1. Legacy v1 archived fixture -> promoted to favorited=true, archivedAt=changedAt;
        //    original file bytes must remain completely untouched.
        let v1_archived_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "sessionId": "v1-arch",
            "createdAt": CREATED,
            "state": "archived",
            "revision": 7,
            "changedAt": CHANGED
        }))
        .unwrap();
        let v1_file = legacy_state_dir.join("v1-arch.json");
        std::fs::write(&v1_file, &v1_archived_bytes).unwrap();
        let expected_v1_arch = legacy_store.read("v1-arch", CREATED).unwrap().unwrap();
        store
            .insert_session(session_doc("v1-arch", CREATED, "ended"))
            .unwrap();
        let imported_v1_arch = store
            .import_legacy_organization_bytes("v1-arch", CREATED, &v1_archived_bytes)
            .unwrap();
        assert_eq!(imported_v1_arch.favorited, true);
        assert_eq!(imported_v1_arch.archived_at.as_deref(), Some(CHANGED));
        assert_eq!(imported_v1_arch.restored_at, None);
        assert_eq!(imported_v1_arch.revision, 7);
        assert_eq!(std::fs::read(&v1_file).unwrap(), v1_archived_bytes);
        let indexed_state: String = store
            .conn
            .query_row("SELECT state FROM sessions WHERE id='v1-arch'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(indexed_state, "archived");

        // 2. Legacy v1 closed fixture -> unfavorited, null timestamps.
        let v1_closed_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "sessionId": "v1-closed",
            "createdAt": CREATED,
            "state": "closed",
            "revision": 2,
            "changedAt": CHANGED
        }))
        .unwrap();
        store
            .insert_session(session_doc("v1-closed", CREATED, "ended"))
            .unwrap();
        let imported_v1_closed = store
            .import_legacy_organization_bytes("v1-closed", CREATED, &v1_closed_bytes)
            .unwrap();
        assert_eq!(imported_v1_closed.favorited, false);
        assert_eq!(imported_v1_closed.archived_at, None);
        assert_eq!(imported_v1_closed.restored_at, None);

        // 3. Legacy v2 with u64::MAX revision, restoredAt, and complete managed worktree details
        //    across all 4 ManagedWorktreeCleanupStatus variants.
        assert_eq!(checked_next_revision(0).unwrap(), 1);
        assert_eq!(checked_next_revision(u64::MAX - 1).unwrap(), u64::MAX);
        assert!(matches!(
            checked_next_revision(u64::MAX),
            Err(StoreError::Invalid(_))
        ));

        let variants = [
            (
                "wt-active",
                ManagedWorktreeCleanupStatus::Active,
                u64::MAX,
                true,
                None,
                Some(RESTORED),
            ),
            (
                "wt-removed",
                ManagedWorktreeCleanupStatus::Removed,
                42,
                false,
                Some(ARCHIVED),
                None,
            ),
            (
                "wt-dirty",
                ManagedWorktreeCleanupStatus::RetainedDirty,
                99,
                true,
                Some(ARCHIVED),
                None,
            ),
            (
                "wt-failed",
                ManagedWorktreeCleanupStatus::RemovalFailed,
                100,
                false,
                Some(ARCHIVED),
                None,
            ),
        ];
        let mut expected_records = Vec::new();
        for (id, cleanup_status, revision, favorited, archived_at, restored_at) in variants {
            let state = if archived_at.is_some() {
                "archived"
            } else {
                "closed"
            };
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": id,
                "createdAt": CREATED,
                "state": state,
                "favorited": favorited,
                "archivedAt": archived_at,
                "restoredAt": restored_at,
                "managedWorktree": {
                    "root": format!("/work/trees/{id}"),
                    "commonDir": "/work/repo/.git",
                    "branch": format!("feat/{id}"),
                    "baseRef": "main",
                    "cleanupStatus": cleanup_status,
                    "cleanupNote": format!("note-{id}"),
                    "hookNote": "hook-ok",
                    "managedHookFiles": [
                        { "relativePath": ".claude/settings.local.json", "sha256": "deadbeef" }
                    ]
                },
                "revision": revision,
                "changedAt": CHANGED
            }))
            .unwrap();
            let expected = decode_organization_record_bytes(&bytes, id).unwrap();
            store
                .insert_session(session_doc(id, CREATED, "ended"))
                .unwrap();
            store
                .import_legacy_organization_bytes(id, CREATED, &bytes)
                .unwrap();
            expected_records.push((id, expected));
        }

        // Reopen database from disk and verify exact round-trip parity with legacy codec.
        drop(store);
        let reopened = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        let reread_v1_arch = reopened.read_organization_row("v1-arch", CREATED).unwrap();
        assert_eq!(
            reread_v1_arch,
            OrganizationLookup::Present(OrganizationRecord {
                version: 2,
                ..expected_v1_arch
            })
        );
        let reread_v1_closed = reopened
            .read_organization_row("v1-closed", CREATED)
            .unwrap();
        assert_eq!(
            reread_v1_closed,
            OrganizationLookup::Present(OrganizationRecord {
                version: 2,
                ..imported_v1_closed
            })
        );
        for (id, expected) in expected_records {
            assert_eq!(
                reopened.read_organization_row(id, CREATED).unwrap(),
                OrganizationLookup::Present(expected)
            );
        }
    }

    #[test]
    fn distinguishes_proven_absence_from_missing_session_and_enforces_revision_0_to_1() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        // Missing session -> SessionMissing (not ProvenAbsent).
        assert_eq!(
            store.read_organization_row("absent", CREATED).unwrap(),
            OrganizationLookup::SessionMissing
        );

        // Existing session without org row -> ProvenAbsent; wrong createdAt -> SessionMissing.
        store
            .insert_session(session_doc("fresh", CREATED, "ended"))
            .unwrap();
        assert_eq!(
            store.read_organization_row("fresh", CREATED).unwrap(),
            OrganizationLookup::ProvenAbsent
        );
        assert_eq!(
            store
                .read_organization_row("fresh", "2026-01-01T00:00:01Z")
                .unwrap(),
            OrganizationLookup::SessionMissing
        );

        // First creation from proven absence must have revision 1.
        let bad_rev = OrganizationRecord {
            version: 2,
            session_id: "fresh".into(),
            created_at: CREATED.into(),
            state: SessionState::Closed,
            favorited: true,
            archived_at: None,
            restored_at: None,
            managed_worktree: None,
            revision: 2,
            changed_at: CHANGED.into(),
        };
        assert!(matches!(
            store.insert_initial_organization_from_absence(&bad_rev),
            Err(StoreError::Conflict)
        ));

        let initial = OrganizationRecord {
            revision: 1,
            ..bad_rev
        };
        store
            .insert_initial_organization_from_absence(&initial)
            .unwrap();
        assert_eq!(
            store.read_organization_row("fresh", CREATED).unwrap(),
            OrganizationLookup::Present(initial.clone())
        );

        // Stale absent expectation fails once the row exists.
        assert!(matches!(
            store.insert_initial_organization_from_absence(&initial),
            Err(StoreError::Conflict)
        ));
    }

    #[test]
    fn rejects_invalid_versions_associations_near_limit_growth_bad_timestamps_and_tampered_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("target", CREATED, "ended"))
            .unwrap();

        // Unknown JSON version (3), revision 0, state=active, unknown extra field.
        for bad in [
            serde_json::json!({
                "version": 3, "sessionId": "target", "createdAt": CREATED,
                "state": "closed", "revision": 1, "changedAt": CHANGED
            }),
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "closed", "favorited": false, "archivedAt": null,
                "restoredAt": null, "managedWorktree": null, "revision": 0, "changedAt": CHANGED
            }),
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "active", "favorited": false, "archivedAt": null,
                "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
            }),
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "closed", "favorited": false, "archivedAt": null,
                "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED,
                "unexpected": true
            }),
        ] {
            let bytes = serde_json::to_vec(&bad).unwrap();
            assert!(
                matches!(
                    store.import_legacy_organization_bytes("target", CREATED, &bytes),
                    Err(StoreError::Invalid(_))
                ),
                "expected Invalid for {bad}"
            );
        }

        // Mismatched creation identity (reused session ID) is rejected without attachment.
        let wrong_creation = serde_json::to_vec(&serde_json::json!({
            "version": 2, "sessionId": "target", "createdAt": "2025-12-31T00:00:00Z",
            "state": "archived", "favorited": true, "archivedAt": ARCHIVED,
            "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
        }))
        .unwrap();
        assert!(matches!(
            store.import_legacy_organization_bytes("target", CREATED, &wrong_creation),
            Err(StoreError::Conflict)
        ));

        // Missing session association is rejected.
        let orphan = serde_json::to_vec(&serde_json::json!({
            "version": 1, "sessionId": "orphan", "createdAt": CREATED,
            "state": "closed", "revision": 1, "changedAt": CHANGED
        }))
        .unwrap();
        assert!(matches!(
            store.import_legacy_organization_bytes("orphan", CREATED, &orphan),
            Err(StoreError::Conflict)
        ));

        // Malformed present timestamps (changedAt, archivedAt, restoredAt) are rejected.
        for bad_ts in [
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "closed", "favorited": false, "archivedAt": null,
                "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": "not-a-date"
            }),
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "archived", "favorited": false, "archivedAt": "bad-archive-time",
                "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
            }),
            serde_json::json!({
                "version": 2, "sessionId": "target", "createdAt": CREATED,
                "state": "closed", "favorited": false, "archivedAt": null,
                "restoredAt": "bad-restore-time", "managedWorktree": null, "revision": 1, "changedAt": CHANGED
            }),
        ] {
            let bytes = serde_json::to_vec(&bad_ts).unwrap();
            assert!(
                matches!(
                    store.import_legacy_organization_bytes("target", CREATED, &bytes),
                    Err(StoreError::Invalid(_))
                ),
                "expected Invalid timestamp for {bad_ts}"
            );
        }

        // Near-limit legacy v2 record (<= 4096 bytes) whose normalized serialization with explicit
        // default fields (`cleanupNote: null`, `hookNote: null`, `managedHookFiles: []`) exceeds 4096 bytes.
        let mut pad_len = 3600;
        let near_limit_bytes = loop {
            let candidate = serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": "target",
                "createdAt": CREATED,
                "state": "closed",
                "favorited": false,
                "archivedAt": null,
                "restoredAt": null,
                "managedWorktree": {
                    "root": format!("/{}", "r".repeat(pad_len)),
                    "commonDir": "/repo/.git",
                    "branch": "main",
                    "baseRef": "main",
                    "cleanupStatus": "active"
                },
                "revision": 1,
                "changedAt": CHANGED
            }))
            .unwrap();
            let decoded = decode_organization_record_bytes(&candidate, "target").unwrap();
            let normalized_len = serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": decoded.session_id,
                "createdAt": decoded.created_at,
                "state": decoded.state,
                "favorited": decoded.favorited,
                "archivedAt": decoded.archived_at,
                "restoredAt": decoded.restored_at,
                "managedWorktree": decoded.managed_worktree,
                "revision": decoded.revision,
                "changedAt": decoded.changed_at,
            }))
            .unwrap()
            .len();
            if candidate.len() as u64 <= MAX_RECORD_BYTES
                && normalized_len as u64 > MAX_RECORD_BYTES
            {
                break candidate;
            }
            pad_len += 1;
            assert!(
                pad_len < 4096,
                "failed to construct near-limit growth fixture"
            );
        };
        assert!(near_limit_bytes.len() as u64 <= MAX_RECORD_BYTES);
        assert!(matches!(
            store.import_legacy_organization_bytes("target", CREATED, &near_limit_bytes),
            Err(StoreError::TooLarge)
        ));

        // Near-limit legacy v1 archived record (<= 4096 bytes) whose v1->v2 promotion
        // (adding favorited/archivedAt/restoredAt/managedWorktree) exceeds 4096 bytes.
        let mut v1_created_len = 3900;
        let (v1_created, near_limit_v1_bytes) = loop {
            let created_val = format!("2026-01-01T00:00:00Z-{}", "c".repeat(v1_created_len));
            let candidate = serde_json::to_vec(&serde_json::json!({
                "version": 1,
                "sessionId": "v1-near-limit",
                "createdAt": created_val,
                "state": "archived",
                "revision": 1,
                "changedAt": CHANGED
            }))
            .unwrap();
            let decoded = decode_organization_record_bytes(&candidate, "v1-near-limit").unwrap();
            let normalized = encode_normalized_v2_record_bytes(&decoded);
            if candidate.len() as u64 <= MAX_RECORD_BYTES
                && matches!(normalized, Err(OrganizationCodecError::TooLarge))
            {
                break (created_val, candidate);
            }
            v1_created_len += 1;
            assert!(
                v1_created_len < 4096,
                "failed to construct near-limit v1 growth fixture"
            );
        };
        assert!(near_limit_v1_bytes.len() as u64 <= MAX_RECORD_BYTES);
        store
            .conn
            .execute(
                "INSERT INTO sessions(id,created_at,revision,search_rowid,metadata,state,harness,model,recency,title)
                 VALUES ('v1-near-limit',?1,'1',999,'{}','closed','codex','gpt-5',0,'Near limit v1')",
                [&v1_created],
            )
            .unwrap();
        assert!(matches!(
            store.import_legacy_organization_bytes(
                "v1-near-limit",
                &v1_created,
                &near_limit_v1_bytes
            ),
            Err(StoreError::TooLarge)
        ));
        assert_eq!(
            store
                .read_organization_row("v1-near-limit", &v1_created)
                .unwrap(),
            OrganizationLookup::ProvenAbsent
        );

        // Deleted session row (deleted = 1) is treated as SessionMissing on read and Conflict on import.
        store
            .insert_session(session_doc("deleted-sess", CREATED, "ended"))
            .unwrap();
        store
            .conn
            .execute("UPDATE sessions SET deleted=1 WHERE id='deleted-sess'", [])
            .unwrap();
        assert_eq!(
            store
                .read_organization_row("deleted-sess", CREATED)
                .unwrap(),
            OrganizationLookup::SessionMissing
        );
        let del_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 2, "sessionId": "deleted-sess", "createdAt": CREATED,
            "state": "closed", "favorited": false, "archivedAt": null,
            "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
        }))
        .unwrap();
        assert!(matches!(
            store.import_legacy_organization_bytes("deleted-sess", CREATED, &del_bytes),
            Err(StoreError::Conflict)
        ));

        // Ensure failed imports never inserted a partial row.
        assert_eq!(
            store.read_organization_row("target", CREATED).unwrap(),
            OrganizationLookup::ProvenAbsent
        );

        // Import one valid row, then tamper with DB directly to prove Corrupt (never ProvenAbsent).
        let valid = serde_json::to_vec(&serde_json::json!({
            "version": 2, "sessionId": "target", "createdAt": CREATED,
            "state": "closed", "favorited": true, "archivedAt": null,
            "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
        }))
        .unwrap();
        store
            .import_legacy_organization_bytes("target", CREATED, &valid)
            .unwrap();
        drop(store);

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE organization SET revision='01' WHERE id='target'",
                [],
            )
            .unwrap();
        }
        let reopened = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        assert!(matches!(
            reopened.read_organization_row("target", CREATED),
            Err(StoreError::Corrupt)
        ));
        drop(reopened);

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE organization SET revision='1', managed_worktree='{\"unknown\":1}' WHERE id='target'",
                [],
            )
            .unwrap();
        }
        let reopened = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        assert!(matches!(
            reopened.read_organization_row("target", CREATED),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn managed_worktree_hook_record_fields_are_preserved_losslessly() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-hooks.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("hooks", CREATED, "ended"))
            .unwrap();
        let record = OrganizationRecord {
            version: 2,
            session_id: "hooks".into(),
            created_at: CREATED.into(),
            state: SessionState::Archived,
            favorited: true,
            archived_at: Some(ARCHIVED.into()),
            restored_at: None,
            managed_worktree: Some(ManagedWorktreeRecord {
                root: "/work/trees/hooks".into(),
                common_dir: "/work/repo/.git".into(),
                branch: "feat/hooks".into(),
                base_ref: "main".into(),
                cleanup_status: ManagedWorktreeCleanupStatus::RetainedDirty,
                cleanup_note: Some("uncommitted edits\n\tM src/main.rs".into()),
                hook_note: Some("2 hooks installed\r\nverified".into()),
                managed_hook_files: vec![
                    ManagedHookFileRecord {
                        relative_path: ".claude/settings.local.json".into(),
                        sha256: "abc123".into(),
                    },
                    ManagedHookFileRecord {
                        relative_path: ".codex/hooks.json".into(),
                        sha256: "def456".into(),
                    },
                ],
            }),
            revision: 1,
            changed_at: CHANGED.into(),
        };
        store
            .insert_initial_organization_from_absence(&record)
            .unwrap();
        drop(store);

        let reopened = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        assert_eq!(
            reopened.read_organization_row("hooks", CREATED).unwrap(),
            OrganizationLookup::Present(record)
        );
    }

    #[test]
    fn archive_restore_and_favorite_transitions_match_legacy_semantics_and_preserve_fields() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        let legacy = Arc::new(OrganizationStore::new(&legacy_root));
        let db_path = dir.path().join("v3-slice2.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("s1", CREATED, "ended"))
            .unwrap();

        let t1 = "2026-01-02T01:00:00Z";
        let t2 = "2026-01-03T01:00:00Z";
        let t3 = "2026-01-04T01:00:00Z";
        let t4 = "2026-01-05T01:00:00Z";
        let t5 = "2026-01-06T01:00:00Z";

        // 0 -> 1: Favorite Closed session.
        legacy.set_favorited_at("s1", CREATED, true, t1).unwrap();
        let r1 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s1".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: t1.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        assert_eq!(r1, legacy.read("s1", CREATED).unwrap().unwrap());

        // 1 -> 2: Archive Closed session (preserves favorited=true, stamps archivedAt, clears restoredAt).
        legacy
            .write_at("s1", CREATED, SessionState::Archived, t2)
            .unwrap();
        let r2 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s1".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: t2.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        assert_eq!(r2, legacy.read("s1", CREATED).unwrap().unwrap());
        assert_eq!(r2.archived_at.as_deref(), Some(t2));
        assert!(r2.favorited);

        // 2 -> 3: Unfavorite while Archived resets archivedAt to t3 for a fresh grace window.
        legacy.set_favorited_at("s1", CREATED, false, t3).unwrap();
        let r3 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s1".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: t3.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: false },
            })
            .unwrap();
        assert_eq!(r3, legacy.read("s1", CREATED).unwrap().unwrap());
        assert_eq!(r3.archived_at.as_deref(), Some(t3));
        assert!(!r3.favorited);

        // 3 -> 4: Re-favorite while Archived preserves existing archivedAt (t3).
        legacy.set_favorited_at("s1", CREATED, true, t4).unwrap();
        let r4 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s1".into(),
                created_at: CREATED.into(),
                expected_revision: 3,
                now: t4.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        assert_eq!(r4, legacy.read("s1", CREATED).unwrap().unwrap());
        assert_eq!(r4.archived_at.as_deref(), Some(t3));
        assert!(r4.favorited);

        // 4 -> 5: Restore Archived session clears archivedAt, stamps restoredAt=t5, preserves favorited=true.
        legacy
            .write_at("s1", CREATED, SessionState::Closed, t5)
            .unwrap();
        let r5 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s1".into(),
                created_at: CREATED.into(),
                expected_revision: 4,
                now: t5.into(),
                intent: OrganizationMutationIntent::Restore,
            })
            .unwrap();
        assert_eq!(r5, legacy.read("s1", CREATED).unwrap().unwrap());
        assert_eq!(r5.state, SessionState::Closed);
        assert_eq!(r5.archived_at, None);
        assert_eq!(r5.restored_at.as_deref(), Some(t5));
        assert!(r5.favorited);

        drop(store);
        let reopened = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        assert_eq!(
            reopened.read_organization_row("s1", CREATED).unwrap(),
            OrganizationLookup::Present(r5)
        );
    }

    #[test]
    fn active_favorite_preserves_lifecycle_and_refuses_archive_or_restore_until_finalized() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-active-fav.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("live-1", CREATED, "running"))
            .unwrap();

        // Cross-state Favorite succeeds on Active without changing sessions.state lifecycle.
        let fav = store
            .apply_organization_mutation(OrganizationMutation {
                id: "live-1".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        assert_eq!(fav.revision, 1);
        assert_eq!(fav.state, SessionState::Closed);
        assert!(fav.favorited);
        let indexed_state: String = store
            .conn
            .query_row("SELECT state FROM sessions WHERE id='live-1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(indexed_state, "active");

        let effective = store
            .read_effective_organization("live-1", CREATED, true)
            .unwrap();
        let EffectiveOrganizationLookup::Known(view) = effective else {
            panic!("expected Known");
        };
        assert!(!view.proven_absent);
        assert_eq!(view.effective_state, SessionState::Active);
        assert_eq!(view.stored_choice, Some(SessionState::Closed));
        assert!(view.favorited);
        assert_eq!(view.revision, 1);

        // Close-first gate: Archive and Restore on Active session are rejected without advancing revision.
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "live-1".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            }),
            Err(StoreError::Conflict)
        ));
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "live-1".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: RESTORED.into(),
                intent: OrganizationMutationIntent::Restore,
            }),
            Err(StoreError::Conflict)
        ));

        // Previous revision (1) remains current after failed operations.
        let unfav = store
            .apply_organization_mutation(OrganizationMutation {
                id: "live-1".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: RESTORED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: false },
            })
            .unwrap();
        assert_eq!(unfav.revision, 2);
        assert!(!unfav.favorited);
    }

    #[test]
    fn archived_choice_survives_producer_lifecycle_regression_while_verified_live_runtime_wins() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-regression.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("arch-reg", CREATED, "ended"))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "arch-reg".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();

        // Producer writes a regressed "running"/"alive" snapshot for the same session.
        let mut regressed = session_doc("arch-reg", CREATED, "running");
        regressed["metadataRevision"] = serde_json::json!("2");
        store.upsert_session_metadata(regressed).unwrap();

        // Stored Archived choice and indexed state remain archived; producer cannot revoke it.
        let indexed_state: String = store
            .conn
            .query_row("SELECT state FROM sessions WHERE id='arch-reg'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(indexed_state, "archived");

        let without_live_runtime = store
            .read_effective_organization("arch-reg", CREATED, false)
            .unwrap();
        let EffectiveOrganizationLookup::Known(view_no_live) = without_live_runtime else {
            panic!("expected Known");
        };
        assert_eq!(view_no_live.effective_state, SessionState::Archived);
        assert_eq!(view_no_live.stored_choice, Some(SessionState::Archived));
        assert_eq!(
            view_no_live.effective_archived_at.as_deref(),
            Some(ARCHIVED)
        );
        assert_eq!(view_no_live.stored_archived_at.as_deref(), Some(ARCHIVED));

        // Verified live runtime overrides effective state to Active and hides effective archivedAt,
        // while retaining stored Archived choice and stored archivedAt intact in SQL.
        let with_live_runtime = store
            .read_effective_organization("arch-reg", CREATED, true)
            .unwrap();
        let EffectiveOrganizationLookup::Known(view_live) = with_live_runtime else {
            panic!("expected Known");
        };
        assert_eq!(view_live.effective_state, SessionState::Active);
        assert_eq!(view_live.stored_choice, Some(SessionState::Archived));
        assert_eq!(view_live.effective_archived_at, None);
        assert_eq!(view_live.stored_archived_at.as_deref(), Some(ARCHIVED));
    }

    #[test]
    fn atomic_archive_with_worktree_cleanup_and_separate_attach_or_cleanup_only_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-wt-mutations.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("wt-sess", CREATED, "running"))
            .unwrap();
        store
            .insert_session(session_doc("plain-sess", CREATED, "ended"))
            .unwrap();

        // Cleanup-only and archive-with-cleanup fail when no managed worktree is attached.
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "plain-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                    cleanup_status: ManagedWorktreeCleanupStatus::Removed,
                    cleanup_note: None,
                },
            }),
            Err(StoreError::Missing)
        ));
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "plain-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive {
                    cleanup: Some((ManagedWorktreeCleanupStatus::Removed, None)),
                },
            }),
            Err(StoreError::Invalid(_))
        ));

        let wt = ManagedWorktreeRecord {
            root: "/work/trees/wt-sess".into(),
            common_dir: "/work/repo/.git".into(),
            branch: "feat/wt".into(),
            base_ref: "main".into(),
            cleanup_status: ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: Some("installed".into()),
            managed_hook_files: vec![ManagedHookFileRecord {
                relative_path: ".claude/settings.local.json".into(),
                sha256: "feedface".into(),
            }],
        };

        // 0 -> 1: Attach managed worktree on Active session.
        let r1 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree { worktree: wt },
            })
            .unwrap();
        assert_eq!(r1.revision, 1);
        assert_eq!(
            r1.managed_worktree.as_ref().unwrap().cleanup_status,
            ManagedWorktreeCleanupStatus::Active
        );

        // 1 -> 2: Favorite preserves worktree.
        let r2 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        assert_eq!(r2.revision, 2);
        assert!(r2.favorited);
        assert!(r2.managed_worktree.is_some());

        // 2 -> 3: Cleanup-only preserves choice, favorited, hook_note, managed_hook_files.
        let r3 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                    cleanup_status: ManagedWorktreeCleanupStatus::RetainedDirty,
                    cleanup_note: Some("uncommitted\nfiles".into()),
                },
            })
            .unwrap();
        assert_eq!(r3.revision, 3);
        assert!(r3.favorited);
        let wt3 = r3.managed_worktree.as_ref().unwrap();
        assert_eq!(
            wt3.cleanup_status,
            ManagedWorktreeCleanupStatus::RetainedDirty
        );
        assert_eq!(wt3.cleanup_note.as_deref(), Some("uncommitted\nfiles"));
        assert_eq!(wt3.hook_note.as_deref(), Some("installed"));
        assert_eq!(wt3.managed_hook_files.len(), 1);

        // Finalize session, then atomically archive + record Removed cleanup status in one transaction.
        let mut closed_doc = session_doc("wt-sess", CREATED, "ended");
        closed_doc["metadataRevision"] = serde_json::json!("2");
        store.upsert_session_metadata(closed_doc).unwrap();

        let r4 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "wt-sess".into(),
                created_at: CREATED.into(),
                expected_revision: 3,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive {
                    cleanup: Some((
                        ManagedWorktreeCleanupStatus::Removed,
                        Some("worktree removed".into()),
                    )),
                },
            })
            .unwrap();
        assert_eq!(r4.revision, 4);
        assert_eq!(r4.state, SessionState::Archived);
        assert_eq!(r4.archived_at.as_deref(), Some(ARCHIVED));
        assert!(r4.favorited);
        let wt4 = r4.managed_worktree.as_ref().unwrap();
        assert_eq!(wt4.cleanup_status, ManagedWorktreeCleanupStatus::Removed);
        assert_eq!(wt4.cleanup_note.as_deref(), Some("worktree removed"));
        assert_eq!(wt4.hook_note.as_deref(), Some("installed"));
        assert_eq!(wt4.managed_hook_files.len(), 1);
    }

    #[test]
    fn mutation_rejects_stale_deleted_reused_overflow_and_oversized_without_partial_effects() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-negatives.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("s-neg", CREATED, "ended"))
            .unwrap();

        let r1 = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s-neg".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        let gen_before: i64 = store
            .conn
            .query_row(
                "SELECT generation FROM store_header WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .unwrap();

        // Stale revision (0 instead of 1) and wrong createdAt (reused ID).
        for (created, expected_rev) in [(CREATED, 0), ("2025-12-31T00:00:00Z", 1)] {
            assert!(matches!(
                store.apply_organization_mutation(OrganizationMutation {
                    id: "s-neg".into(),
                    created_at: created.into(),
                    expected_revision: expected_rev,
                    now: ARCHIVED.into(),
                    intent: OrganizationMutationIntent::Archive { cleanup: None },
                }),
                Err(StoreError::Conflict)
            ));
        }

        // Oversized managed worktree pushing normalized v2 record > 4 KiB fails cleanly.
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "s-neg".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: ManagedWorktreeRecord {
                        root: format!("/{}", "x".repeat(4000)),
                        common_dir: "/repo/.git".into(),
                        branch: "main".into(),
                        base_ref: "main".into(),
                        cleanup_status: ManagedWorktreeCleanupStatus::Active,
                        cleanup_note: None,
                        hook_note: None,
                        managed_hook_files: vec![],
                    },
                },
            }),
            Err(StoreError::TooLarge)
        ));

        // Verify zero partial effects: generation and row unchanged.
        let gen_after: i64 = store
            .conn
            .query_row(
                "SELECT generation FROM store_header WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gen_after, gen_before);
        assert_eq!(
            store.read_organization_row("s-neg", CREATED).unwrap(),
            OrganizationLookup::Present(r1)
        );

        // Deleted session rejects mutations.
        store
            .conn
            .execute("UPDATE sessions SET deleted=1 WHERE id='s-neg'", [])
            .unwrap();
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "s-neg".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: false },
            }),
            Err(StoreError::Conflict)
        ));

        // Revision counter exhaustion at u64::MAX rejects mutation cleanly.
        store
            .insert_session(session_doc("s-max", CREATED, "ended"))
            .unwrap();
        let max_bytes = serde_json::to_vec(&serde_json::json!({
            "version": 2, "sessionId": "s-max", "createdAt": CREATED,
            "state": "closed", "favorited": false, "archivedAt": null,
            "restoredAt": null, "managedWorktree": null, "revision": u64::MAX, "changedAt": CHANGED
        }))
        .unwrap();
        store
            .import_legacy_organization_bytes("s-max", CREATED, &max_bytes)
            .unwrap();
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "s-max".into(),
                created_at: CREATED.into(),
                expected_revision: u64::MAX,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            }),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn bounded_favorites_and_known_absence_views_preserve_projection_boundaries_and_fail_closed_on_corrupt(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v3-favorites.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        // Proven absence projection check.
        store
            .insert_session(session_doc("unorg", CREATED, "ended"))
            .unwrap();
        let absent = store
            .read_effective_organization("unorg", CREATED, false)
            .unwrap();
        let EffectiveOrganizationLookup::Known(absent_view) = absent else {
            panic!("expected Known");
        };
        assert!(absent_view.proven_absent);
        assert_eq!(absent_view.revision, 0);
        assert!(!absent_view.favorited);
        assert_eq!(absent_view.stored_choice, None);
        assert_eq!(absent_view.effective_state, SessionState::Closed);
        assert_eq!(absent_view.effective_archived_at, None);
        assert_eq!(absent_view.managed_worktree_projection, None);

        // Seed 3 cross-state favorites with distinct recency timestamps + 1 non-favorite.
        for (id, status, last_act) in [
            ("fav-active", "running", "2026-01-05T00:00:00Z"),
            ("fav-closed", "ended", "2026-01-04T00:00:00Z"),
            ("fav-arch", "ended", "2026-01-03T00:00:00Z"),
        ] {
            let mut doc = session_doc(id, CREATED, status);
            doc["lastActivity"] = serde_json::json!(last_act);
            store.insert_session(doc).unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: id.into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: CHANGED.into(),
                    intent: OrganizationMutationIntent::SetFavorited { favorited: true },
                })
                .unwrap();
        }
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "fav-arch".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "fav-closed".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: ManagedWorktreeRecord {
                        root: "/work/trees/fav-closed".into(),
                        common_dir: "/secret/common-dir/.git".into(),
                        branch: "feat/fav".into(),
                        base_ref: "main".into(),
                        cleanup_status: ManagedWorktreeCleanupStatus::Active,
                        cleanup_note: None,
                        hook_note: Some("hook-ok".into()),
                        managed_hook_files: vec![ManagedHookFileRecord {
                            relative_path: ".claude/settings.local.json".into(),
                            sha256: "secret-hash".into(),
                        }],
                    },
                },
            })
            .unwrap();

        // Invalid page limits and cursor IDs are rejected.
        assert!(matches!(
            store.list_favorites(0, None),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.list_favorites(101, None),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.list_favorites(10, Some((0, "../bad-id"))),
            Err(StoreError::Invalid(_))
        ));

        // Seed an equal-recency tie-break favorite, a non-favorited org row, and a deleted favorite
        // to verify exact (recency DESC, id DESC) ordering and exclusion rules.
        for (id, status, last_act, favorite, mark_deleted) in [
            ("fav-tie-a", "ended", "2026-01-04T00:00:00Z", true, false),
            ("not-fav-org", "ended", "2026-01-06T00:00:00Z", false, false),
            ("fav-deleted", "ended", "2026-01-07T00:00:00Z", true, true),
        ] {
            let mut doc = session_doc(id, CREATED, status);
            doc["lastActivity"] = serde_json::json!(last_act);
            store.insert_session(doc).unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: id.into(),
                    created_at: CREATED.into(),
                    expected_revision: 0,
                    now: CHANGED.into(),
                    intent: OrganizationMutationIntent::SetFavorited {
                        favorited: favorite,
                    },
                })
                .unwrap();
            if mark_deleted {
                store
                    .conn
                    .execute("UPDATE sessions SET deleted=1 WHERE id=?1", [id])
                    .unwrap();
            }
        }

        // Page 1 (limit 2): fav-active (01-05), then equal-recency tie-break fav-tie-a > fav-closed (01-04).
        let p1 = store.list_favorites(2, None).unwrap();
        assert!(p1.has_more);
        assert_eq!(
            p1.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["fav-active", "fav-tie-a"]
        );
        assert_eq!(p1.rows[0].indexed_state, "active");
        assert_eq!(p1.rows[0].organization_revision, "1");
        assert_eq!(p1.rows[1].indexed_state, "closed");

        // Page 2 using (recency, id) anchor: crosses equal-recency tie to fav-closed, then fav-arch.
        let last = p1.rows.last().unwrap();
        let p2 = store
            .list_favorites(2, Some((last.recency, last.id.as_str())))
            .unwrap();
        assert!(!p2.has_more);
        assert_eq!(
            p2.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["fav-closed", "fav-arch"]
        );
        assert_eq!(p2.rows[0].indexed_state, "closed");
        assert_eq!(p2.rows[0].organization_revision, "2");
        assert_eq!(p2.rows[1].stored_choice, SessionState::Archived);
        assert_eq!(p2.rows[1].indexed_state, "archived");

        // Prove bounded ordered access path for both first-page and cursor-page queries:
        // must use history_favorites index with zero temp B-tree sorting.
        for (label, sql, params_count) in [
            ("first-page", FAVORITES_FIRST_PAGE_SQL, 1usize),
            ("next-page", FAVORITES_NEXT_PAGE_SQL, 3usize),
        ] {
            let plan_sql = format!("EXPLAIN QUERY PLAN {sql}");
            let mut stmt = store.conn.prepare(&plan_sql).unwrap();
            let details: Vec<String> = if params_count == 1 {
                stmt.query_map([10_i64], |r| r.get::<_, String>(3))
                    .unwrap()
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .unwrap()
            } else {
                stmt.query_map(rusqlite::params![1_000_i64, "fav-tie-a", 10_i64], |r| {
                    r.get::<_, String>(3)
                })
                .unwrap()
                .collect::<std::result::Result<Vec<_>, _>>()
                .unwrap()
            };
            let joined_plan = details.join(" | ");
            assert!(
                joined_plan.contains("history_favorites"),
                "{label} plan must use history_favorites index: {joined_plan}"
            );
            assert!(
                !joined_plan.contains("TEMP B-TREE"),
                "{label} plan must not sort with a temp B-tree: {joined_plan}"
            );
            assert!(
                !joined_plan.contains("SCAN "),
                "{label} plan must not full-scan any table: {joined_plan}"
            );
        }

        // Verify producer metadata upsert preserves sessions.favorited and updates ordering.
        let mut updated_fav = session_doc("fav-arch", CREATED, "ended");
        updated_fav["metadataRevision"] = serde_json::json!("2");
        updated_fav["lastActivity"] = serde_json::json!("2026-01-09T00:00:00Z");
        store.upsert_session_metadata(updated_fav).unwrap();
        let after_upsert = store.list_favorites(2, None).unwrap();
        assert_eq!(after_upsert.rows[0].id, "fav-arch");
        let mut restore_order = session_doc("fav-arch", CREATED, "ended");
        restore_order["metadataRevision"] = serde_json::json!("3");
        restore_order["lastActivity"] = serde_json::json!("2026-01-03T00:00:00Z");
        store.upsert_session_metadata(restore_order).unwrap();

        // Serialized FavoriteSummaryRow must encode revision as String and never expose raw custody fields.
        let serialized_wt_row = serde_json::to_string(&p2.rows[0]).unwrap();
        assert!(serialized_wt_row.contains("\"organizationRevision\":\"2\""));
        assert!(serialized_wt_row.contains("/work/trees/fav-closed"));
        assert!(!serialized_wt_row.contains("commonDir"));
        assert!(!serialized_wt_row.contains("managedHookFiles"));
        assert!(!serialized_wt_row.contains("secret-hash"));

        // Restore on non-archived and Archive on already-archived both fail with Conflict.
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "unorg".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: RESTORED.into(),
                intent: OrganizationMutationIntent::Restore,
            }),
            Err(StoreError::Conflict)
        ));
        assert!(matches!(
            store.apply_organization_mutation(OrganizationMutation {
                id: "fav-arch".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: ARCHIVED.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            }),
            Err(StoreError::Conflict)
        ));
        assert_eq!(
            store
                .read_effective_organization("no-such-session", CREATED, false)
                .unwrap(),
            EffectiveOrganizationLookup::SessionMissing
        );

        // Tampering with a favorited row fails closed with Corrupt (never silently omitted),
        // including invalid revision, mismatched creation association, sessions/org favorite drift,
        // and missing organization row while sessions.favorited=1.
        store
            .conn
            .execute(
                "UPDATE organization SET revision='01' WHERE id='fav-arch'",
                [],
            )
            .unwrap();
        assert!(matches!(
            store.list_favorites(10, None),
            Err(StoreError::Corrupt)
        ));
        store
            .conn
            .execute(
                "UPDATE organization SET revision='2' WHERE id='fav-arch'",
                [],
            )
            .unwrap();
        assert_eq!(store.list_favorites(10, None).unwrap().rows.len(), 4);

        // Drift: sessions.favorited=1 while organization.favorited=0 must fail closed.
        store
            .conn
            .execute(
                "UPDATE organization SET favorited=0 WHERE id='fav-arch'",
                [],
            )
            .unwrap();
        assert!(matches!(
            store.list_favorites(10, None),
            Err(StoreError::Corrupt)
        ));
        store
            .conn
            .execute(
                "UPDATE organization SET favorited=1 WHERE id='fav-arch'",
                [],
            )
            .unwrap();

        // Drift: sessions.favorited=1 while organization row is missing must fail closed.
        store
            .conn
            .execute("UPDATE sessions SET favorited=1 WHERE id='unorg'", [])
            .unwrap();
        assert!(matches!(
            store.list_favorites(10, None),
            Err(StoreError::Corrupt)
        ));
        store
            .conn
            .execute("UPDATE sessions SET favorited=0 WHERE id='unorg'", [])
            .unwrap();

        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "PRAGMA foreign_keys = OFF;
             UPDATE organization SET created_at='2025-01-01T00:00:00Z' WHERE id='fav-arch';",
        )
        .unwrap();
        drop(raw);
        assert!(matches!(
            store.list_favorites(10, None),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn schema_4_transfer_fences_ddl_shape_checks_and_strict_v3_refusal_without_byte_mutation() {
        assert_eq!(ORDINARY_ORG_PARITY_SCHEMA_VERSION, 4);
        let dir = tempfile::tempdir().unwrap();

        // 1. Fresh v4 store creates transfer_fences with ON DELETE RESTRICT on session_id
        //    and no FK on owner_session_id.
        let v4_path = dir.path().join("v4.sqlite");
        let mut store = SchemaV3ParityStore::create(&v4_path, WORKSPACE).unwrap();
        store
            .insert_session(session_doc("pred-1", CREATED, "ended"))
            .unwrap();
        // owner_session_id does NOT need to exist in sessions.
        let pred_fence = store
            .import_legacy_transfer_fence("pred-1", "deleted-succ-1")
            .unwrap();
        assert_eq!(
            pred_fence,
            TransferFenceRecord {
                session_id: "pred-1".into(),
                owner_session_id: "deleted-succ-1".into(),
                role: TransferFenceRole::Predecessor,
                canonical_root: None,
                fenced_at: None,
            }
        );
        // Deleting a fenced session directly must be blocked by ON DELETE RESTRICT.
        assert!(store
            .conn
            .execute("DELETE FROM sessions WHERE id='pred-1'", [])
            .is_err());

        // Successor fence when owner == session_id.
        store
            .insert_session(session_doc("succ-1", CREATED, "ended"))
            .unwrap();
        let succ_fence = store
            .import_legacy_transfer_fence("succ-1", "succ-1")
            .unwrap();
        assert_eq!(succ_fence.role, TransferFenceRole::Successor);

        let (count, digest1) = compute_transfer_fences_digest(store.conn()).unwrap();
        assert_eq!(count, 2);
        assert_eq!(digest1.len(), 64);
        let exported = store.export_all_transfer_fences().unwrap();
        assert_eq!(exported, vec![pred_fence, succ_fence]);

        // Digest changes deterministically when a fence row changes.
        store
            .conn
            .execute(
                "UPDATE transfer_fences SET canonical_root='/wt/a', fenced_at=?1 WHERE session_id='succ-1'",
                [CHANGED],
            )
            .unwrap();
        let (count2, digest2) = compute_transfer_fences_digest(store.conn()).unwrap();
        assert_eq!(count2, 2);
        assert_ne!(digest1, digest2);
        drop(store);

        // 2. Runtime openers refuse schema 3 without mutating a single byte, while dual-version
        //    read-only openers accept both schema 3 and schema 4 without sidecars.
        let v3_path = dir.path().join("v3.sqlite");
        create_legacy_schema_v3_fixture(&v3_path, WORKSPACE);
        let v3_bytes_before = std::fs::read(&v3_path).unwrap();

        assert!(matches!(
            SchemaV3ParityStore::open(&v3_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
        assert!(matches!(
            Database::open(&v3_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
        assert!(matches!(
            SchemaV3ParityStore::open_read_only(&v3_path, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
        assert_eq!(std::fs::read(&v3_path).unwrap(), v3_bytes_before);

        let ro_v3 =
            SchemaV3ParityStore::open_read_only_accepting_v3_or_v4(&v3_path, WORKSPACE).unwrap();
        assert_eq!(ro_v3.header_snapshot().unwrap().schema_version, 3);
        drop(ro_v3);
        let imm_v3 =
            SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(&v3_path, WORKSPACE)
                .unwrap();
        assert_eq!(imm_v3.header_snapshot().unwrap().schema_version, 3);
        drop(imm_v3);
        assert_eq!(std::fs::read(&v3_path).unwrap(), v3_bytes_before);

        let imm_v4 =
            SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(&v4_path, WORKSPACE)
                .unwrap();
        assert_eq!(imm_v4.header_snapshot().unwrap().schema_version, 4);
        drop(imm_v4);

        // 3. Dropping transfer_fences_owner index or replacing ON DELETE RESTRICT with CASCADE fails open.
        let no_owner_idx = dir.path().join("no-owner-idx.sqlite");
        drop(SchemaV3ParityStore::create(&no_owner_idx, WORKSPACE).unwrap());
        {
            let conn = Connection::open(&no_owner_idx).unwrap();
            conn.execute("DROP INDEX transfer_fences_owner", [])
                .unwrap();
        }
        assert!(matches!(
            SchemaV3ParityStore::open(&no_owner_idx, WORKSPACE),
            Err(StoreError::Unsupported)
        ));

        let cascade_fk = dir.path().join("cascade-fk.sqlite");
        drop(SchemaV3ParityStore::create(&cascade_fk, WORKSPACE).unwrap());
        {
            let conn = Connection::open(&cascade_fk).unwrap();
            conn.execute_batch(
                "DROP TABLE transfer_fences;
                 CREATE TABLE transfer_fences (
                   session_id TEXT PRIMARY KEY,
                   owner_session_id TEXT NOT NULL,
                   role TEXT NOT NULL CHECK(role IN ('predecessor','successor')),
                   canonical_root TEXT CHECK(canonical_root IS NULL OR length(CAST(canonical_root AS BLOB)) BETWEEN 1 AND 4096),
                   fenced_at TEXT,
                   FOREIGN KEY(session_id) REFERENCES sessions(id) ON DELETE CASCADE
                 ) STRICT;
                 CREATE INDEX transfer_fences_owner ON transfer_fences(owner_session_id);",
            )
            .unwrap();
        }
        assert!(matches!(
            SchemaV3ParityStore::open(&cascade_fk, WORKSPACE),
            Err(StoreError::Unsupported)
        ));
    }

    #[test]
    fn admit_worktree_transfer_commits_managed_and_bound_atomically_and_enforces_fences() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&db_path, "/workspace").unwrap();

        let wt = ManagedWorktreeRecord {
            root: "/wt/managed".into(),
            common_dir: "/repo/.git".into(),
            branch: "feat/managed".into(),
            base_ref: "main".into(),
            cleanup_status: ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: vec![],
        };

        // 1. Managed transfer: predecessor with active managed worktree.
        db.insert_with_worktree(
            super::super::tests::closed_document("pred-m"),
            Some(wt.clone()),
        )
        .unwrap();
        assert!(db
            .has_competing_managed_worktree("other", Path::new("/wt/managed"))
            .unwrap());
        assert!(!db
            .has_competing_managed_worktree("pred-m", Path::new("/wt/managed"))
            .unwrap());

        let gen_before: i64 = db
            .conn
            .query_row(
                "SELECT generation FROM store_header WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let mut succ_m_doc = super::super::tests::document("succ-m");
        succ_m_doc["harnessId"] = serde_json::json!("claude-code");
        succ_m_doc["cwd"] = serde_json::json!("/wt/managed");
        db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
            predecessor_id: "pred-m".into(),
            predecessor_created_at: CREATED.into(),
            expected_predecessor_organization_revision: 1,
            expected_predecessor_managed_worktree: Some(wt.clone()),
            canonical_root: "/wt/managed".into(),
            successor_document: succ_m_doc,
            successor_managed_worktree: Some(wt.clone()),
            fenced_at: CHANGED.into(),
        })
        .unwrap();

        let gen_after: i64 = db
            .conn
            .query_row(
                "SELECT generation FROM store_header WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(gen_after > gen_before);
        assert!(db.get("succ-m").unwrap().is_some());

        // Both predecessor and successor are fenced; successor has organization row attached.
        let pred_view = match db.effective_organization("pred-m", CREATED, false).unwrap() {
            EffectiveOrganizationLookup::Known(v) => v,
            EffectiveOrganizationLookup::SessionMissing => panic!("pred-m missing"),
        };
        assert!(pred_view.transfer_blocked);
        let succ_view = match db.effective_organization("succ-m", CREATED, true).unwrap() {
            EffectiveOrganizationLookup::Known(v) => v,
            EffectiveOrganizationLookup::SessionMissing => panic!("succ-m missing"),
        };
        assert!(succ_view.transfer_blocked);
        assert!(!succ_view.proven_absent);
        assert_eq!(succ_view.managed_worktree_custody.as_ref(), Some(&wt));

        // UpdateManagedWorktreeHooks is allowed ONLY on a fenced successor when core identity matches.
        let mut reconciled = wt.clone();
        reconciled.hook_note = Some("Claude hooks reconciled".into());
        reconciled
            .managed_hook_files
            .push(crate::session_archive::ManagedHookFileRecord {
                relative_path: ".claude/settings.local.json".into(),
                sha256: "b".repeat(64),
            });
        let updated_org = db
            .apply_organization_mutation(OrganizationMutation {
                id: "succ-m".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                    worktree: reconciled.clone(),
                },
            })
            .unwrap();
        assert_eq!(updated_org.revision, 2);
        assert_eq!(updated_org.managed_worktree.as_ref(), Some(&reconciled));

        // Attempting to change root/cleanup_status via UpdateManagedWorktreeHooks fails Conflict.
        let mut tampered = reconciled.clone();
        tampered.root = "/wt/other".into();
        assert!(matches!(
            db.apply_organization_mutation(OrganizationMutation {
                id: "succ-m".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                    worktree: tampered,
                },
            }),
            Err(StoreError::Conflict)
        ));
        let mut tampered_status = reconciled.clone();
        tampered_status.cleanup_status = ManagedWorktreeCleanupStatus::Removed;
        assert!(matches!(
            db.apply_organization_mutation(OrganizationMutation {
                id: "succ-m".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                    worktree: tampered_status,
                },
            }),
            Err(StoreError::Conflict)
        ));

        // UpdateManagedWorktreeHooks on fenced predecessor is rejected.
        assert!(matches!(
            db.apply_organization_mutation(OrganizationMutation {
                id: "pred-m".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                    worktree: reconciled.clone(),
                },
            }),
            Err(StoreError::Conflict)
        ));

        // Other org mutations on fenced successor remain rejected.
        assert!(matches!(
            db.apply_organization_mutation(OrganizationMutation {
                id: "succ-m".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            }),
            Err(StoreError::Conflict)
        ));

        // finish_worktree_transfer refuses predecessor ID and removes only successor fence.
        assert!(matches!(
            db.finish_worktree_transfer("pred-m"),
            Err(StoreError::Conflict)
        ));
        db.finish_worktree_transfer("succ-m").unwrap();
        assert!(matches!(
            db.finish_worktree_transfer("succ-m"),
            Err(StoreError::Conflict)
        ));

        let pred_after = match db.effective_organization("pred-m", CREATED, false).unwrap() {
            EffectiveOrganizationLookup::Known(v) => v,
            EffectiveOrganizationLookup::SessionMissing => panic!("pred-m missing"),
        };
        assert!(pred_after.transfer_blocked);
        let succ_after = match db.effective_organization("succ-m", CREATED, true).unwrap() {
            EffectiveOrganizationLookup::Known(v) => v,
            EffectiveOrganizationLookup::SessionMissing => panic!("succ-m missing"),
        };
        assert!(!succ_after.transfer_blocked);

        // 2. Bound transfer (owner.managed == None): leaves successor organization ProvenAbsent.
        db.insert(super::super::tests::closed_document("pred-b"))
            .unwrap();
        let mut succ_b_doc = super::super::tests::document("succ-b");
        succ_b_doc["harnessId"] = serde_json::json!("claude-code");
        succ_b_doc["cwd"] = serde_json::json!("/wt/bound");
        db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
            predecessor_id: "pred-b".into(),
            predecessor_created_at: CREATED.into(),
            expected_predecessor_organization_revision: 0,
            expected_predecessor_managed_worktree: None,
            canonical_root: "/wt/bound".into(),
            successor_document: succ_b_doc,
            successor_managed_worktree: None,
            fenced_at: CHANGED.into(),
        })
        .unwrap();

        let succ_b_view = match db.effective_organization("succ-b", CREATED, true).unwrap() {
            EffectiveOrganizationLookup::Known(v) => v,
            EffectiveOrganizationLookup::SessionMissing => panic!("succ-b missing"),
        };
        assert!(succ_b_view.proven_absent);
        assert!(succ_b_view.transfer_blocked);
        assert!(succ_b_view.managed_worktree_custody.is_none());

        // UpdateManagedWorktreeHooks on a bound session with no managed_worktree returns Missing.
        assert!(matches!(
            db.apply_organization_mutation(OrganizationMutation {
                id: "succ-b".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: CHANGED.into(),
                intent: OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                    worktree: wt.clone(),
                },
            }),
            Err(StoreError::Missing)
        ));

        // 3. Rejections leave DB completely untouched:
        //    already-fenced, active (non-closed), pending deletion_jobs, archived,
        //    mismatched org revision / managed_worktree, occupied successor ID, competing manager.
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-b".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/bound".into(),
                successor_document: super::super::tests::document("succ-b2"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-b2").unwrap().is_none());

        // Active (non-closed) predecessor cannot transfer.
        db.insert(super::super::tests::document("pred-active"))
            .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-active".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/active".into(),
                successor_document: super::super::tests::document("succ-active"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-active").unwrap().is_none());

        // Predecessor with pending deletion_jobs cannot transfer.
        db.insert(super::super::tests::closed_document("pred-del"))
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO deletion_jobs (id, created_at, progress) VALUES ('pred-del', ?1, 0)",
                [CREATED],
            )
            .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-del".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/del".into(),
                successor_document: super::super::tests::document("succ-del"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-del").unwrap().is_none());

        // Mismatched expected org revision and mismatched managed_worktree fail Conflict.
        let wt_mismatch = ManagedWorktreeRecord {
            root: "/wt/mismatch".into(),
            ..wt.clone()
        };
        db.insert_with_worktree(
            super::super::tests::closed_document("pred-rev"),
            Some(wt_mismatch.clone()),
        )
        .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-rev".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: Some(wt_mismatch.clone()),
                canonical_root: "/wt/mismatch".into(),
                successor_document: super::super::tests::document("succ-rev"),
                successor_managed_worktree: Some(wt_mismatch.clone()),
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-rev".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 1,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/mismatch".into(),
                successor_document: super::super::tests::document("succ-rev"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-rev").unwrap().is_none());

        // Occupied successor ID (existing session or tombstoned session) fails Conflict without fencing predecessor.
        db.insert(super::super::tests::closed_document("pred-occ"))
            .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-occ".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/occ".into(),
                successor_document: super::super::tests::document("succ-m"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(!session_has_transfer_fence(&db.conn, "pred-occ").unwrap());

        db.insert(super::super::tests::closed_document("tomb-succ"))
            .unwrap();
        db.begin_delete(super::super::testing_delete_request(
            "tomb-succ",
            CREATED,
            "0",
            "0",
        ))
        .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-occ".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/occ".into(),
                successor_document: super::super::tests::document("tomb-succ"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(!session_has_transfer_fence(&db.conn, "pred-occ").unwrap());

        // Archived predecessor cannot transfer.
        db.insert(super::super::tests::closed_document("pred-arch"))
            .unwrap();
        db.apply_organization_mutation(OrganizationMutation {
            id: "pred-arch".into(),
            created_at: CREATED.into(),
            expected_revision: 0,
            now: CHANGED.into(),
            intent: OrganizationMutationIntent::Archive { cleanup: None },
        })
        .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-arch".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 1,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/arch".into(),
                successor_document: super::super::tests::document("succ-arch"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-arch").unwrap().is_none());

        // Competing active managed worktree in another session blocks bound transfer on same root.
        db.insert(super::super::tests::closed_document("pred-comp"))
            .unwrap();
        assert!(matches!(
            db.admit_worktree_transfer(SqlWorktreeTransferAdmission {
                predecessor_id: "pred-comp".into(),
                predecessor_created_at: CREATED.into(),
                expected_predecessor_organization_revision: 0,
                expected_predecessor_managed_worktree: None,
                canonical_root: "/wt/managed".into(),
                successor_document: super::super::tests::document("succ-comp"),
                successor_managed_worktree: None,
                fenced_at: CHANGED.into(),
            }),
            Err(StoreError::Conflict)
        ));
        assert!(db.get("succ-comp").unwrap().is_none());
        assert!(!session_has_transfer_fence(&db.conn, "pred-comp").unwrap());
    }
}
