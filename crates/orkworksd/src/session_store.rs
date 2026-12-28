//! Private ordinary-session persistence. Production selection belongs to #1244.
#![allow(dead_code)] // Isolated adapter until recoverable format-2 activation.
mod conditional_attention;
mod internal_inventory;
mod internal_mutations;
#[allow(unused_imports)]
pub(crate) use conditional_attention::AttentionProof;
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) use internal_inventory::valid_session_id;
#[allow(unused_imports)]
// Internal inventory queries become production paths at qualified cutover.
pub(crate) use internal_inventory::{
    InternalCursor, InternalInventoryFilter, InternalInventoryPage, InternalInventoryQuery,
    InternalInventorySnapshot, InternalSessionRecord, InternalSessionState, InventorySnapshotScope,
    MembershipBatch, RetainedMembership, UnresolvedLifecycleCandidate, UnresolvedLifecyclePage,
    WorkspaceInventoryCounts, INTERNAL_CHUNK_MAX_ROWS, INTERNAL_INVENTORY_MAX_ROWS,
    INTERNAL_PAGE_MAX_BYTES, MEMBERSHIP_BATCH_MAX_IDS, RETAINED_MEMBERSHIP_MAX_IDS,
};
#[allow(unused_imports)] // Internal API becomes a production path only at qualified cutover.
pub(crate) use internal_mutations::InternalMutationResult;
mod activation;
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) use activation::detect_unexpected_legacy_writes_while_open;
#[cfg(test)]
pub(crate) use activation::{activate_store_fixture, publish_staged_activation};
mod assessment_sources;
mod backup;
mod deletion_recovery;
mod detail;
mod legacy_admission;
mod legacy_drift;
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) mod maintenance;
mod org_parity;
mod org_parity_protection;
#[allow(unused_imports)] // TransferFence types and sibling reader are consumed by Slice 2+.
pub(crate) use org_parity::{
    EffectiveOrganizationLookup, EffectiveOrganizationView, OrganizationMutation,
    OrganizationMutationIntent, SqlWorktreeTransferAdmission, TransferFenceRecord,
    TransferFenceRole,
};
#[allow(unused_imports)] // Sibling SQLite inspection is wired into transfer_leases in Slice 2.
pub(crate) use org_parity_protection::{
    archive_age_origin, delete_age_origin, inspect_sqlite_workspace_worktree_conflict,
    ManualDeleteRequest, ManualDeleteWorktreeOutcome, DELETE_PROGRESS_ALL_REQUIRED,
    DELETE_PROGRESS_IMAGES, DELETE_PROGRESS_RECOMMENDATIONS, DELETE_PROGRESS_REPLAY,
    DELETE_PROGRESS_SETTINGS, DELETE_PROGRESS_WORKFLOW,
};
mod org_parity_qualification;
mod org_parity_staging;
mod queries;
mod recovery_qualification;
#[allow(unused_imports)] // Source-only recovery interface until qualified cutover.
pub(crate) use deletion_recovery::{
    CleanupStatus, DeletionCursor, DeletionPage, DeletionRecord, SqlDeletionIdentity,
};
#[allow(unused_imports)] // Detail projection becomes production path at qualified cutover.
pub(crate) use detail::{
    DetailAvailability, DetailAvailabilityInput, DetailAvailabilityResolver,
    LocalDetailAvailabilityResolver, RecordedFacts, ResourceAvailability,
};
pub(crate) use legacy_admission::{
    has_cutover_evidence, require_no_cutover_evidence, select_session_storage,
};
mod notices;
mod worker;
pub(crate) use notices::OpeningNotices;
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) use notices::{Cleanup, KeptWorktree, LegacyFiles};
#[allow(unused_imports)] // Query DTOs are consumed by the later format-2 adapter.
pub(crate) use queries::{
    Cursor, HistoryQuery, Page, RetentionQuery, RetentionRow, RetentionStage, Summary,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{path::Path, time::Duration};
#[cfg(test)]
pub(crate) use worker::testing as test_worker;
#[allow(unused_imports)] // Format selection is intentionally not enabled here.
pub(crate) use worker::{
    ExecutionGrant, ExecutionRequest, InternalCompletion, InternalMutationTicket,
    LiveResponseBytes, OrganizationChange, OrganizationCompletion, PreparedInternalMutation,
    PreparedOrganization, PreparedWorktreeTransfer, RuntimeWriteResources, SessionStore,
    WorktreeTransferTicket,
};

#[derive(Debug)]
pub(crate) enum StoreError {
    Conflict,
    Missing,
    Unauthorized,
    Invalid(String),
    Unsupported,
    Corrupt,
    Busy,
    DiskFull,
    TooLarge,
    QueueFull,
    Expired,
    Cancelled,
    Unavailable,
    Io(std::io::Error),
    Sql(rusqlite::Error),
}
impl StoreError {
    /// Whether the same write may succeed later.
    pub(crate) fn is_temporary(&self) -> bool {
        use rusqlite::ErrorCode::{CannotOpen, SystemIoFailure};
        use StoreError::*;
        match self {
            Conflict | Busy | DiskFull | QueueFull | Expired | Cancelled | Unavailable | Io(_) => {
                true
            }
            Sql(error) => matches!(
                error.sqlite_error_code(),
                Some(CannotOpen | SystemIoFailure)
            ),
            _ => false,
        }
    }
}
impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "session storage: {self:?}")
    }
}
impl std::error::Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        match e.sqlite_error_code() {
            Some(DatabaseBusy | DatabaseLocked) => Self::Busy,
            Some(DiskFull) => Self::DiskFull,
            Some(DatabaseCorrupt | NotADatabase) => Self::Corrupt,
            Some(OperationInterrupted) => Self::Expired,
            _ => Self::Sql(e),
        }
    }
}
impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Invalid(e.to_string())
    }
}
type Result<T> = std::result::Result<T, StoreError>;
const APP_ID: i64 = 0x4f575353;
const MAX_RECORD: usize = 1024 * 1024;
pub(crate) const HISTORY_CURSOR_MAX_BYTES: usize = 2 * 1024;
pub(crate) const HISTORY_PAGE_MAX_BYTES: usize = 256 * 1024;

pub(crate) const SESSION_SUMMARY_MAX_BYTES: usize = 8 * 1024;
const LIVE_RESPONSE_ENVELOPE_BYTES: usize = 16 * 1024;
pub(crate) const LIVE_RESPONSE_MAX_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const LIVE_RESPONSE_MAX_ROWS: usize =
    (LIVE_RESPONSE_MAX_BYTES - LIVE_RESPONSE_ENVELOPE_BYTES) / SESSION_SUMMARY_MAX_BYTES;

pub(crate) fn live_response_byte_bound(count: usize) -> usize {
    count
        .saturating_mul(SESSION_SUMMARY_MAX_BYTES)
        .saturating_add(LIVE_RESPONSE_ENVELOPE_BYTES)
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct OrganizationRecord {
    pub(crate) document: serde_json::Value,
    pub(crate) state: String,
    pub(crate) organization_revision: String,
}
impl OrganizationRecord {
    /// Canonical closure, independent of the indexed state.
    pub(crate) fn finalized(&self) -> Result<bool> {
        let record: crate::metadata::session_transactions::RevisionedSession =
            serde_json::from_value(self.document.clone())?;
        Ok(recorded_state(&record.metadata) == "closed")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct OpeningIdentity {
    epoch: String,
}

impl OpeningIdentity {
    pub(crate) fn epoch(&self) -> &str {
        &self.epoch
    }
}

struct Database {
    conn: Connection,
    workspace: String,
    // History cursors expire on reopen even when the durable store epoch survives.
    history_cursor_instance: String,
    // Monotonic per-opening counter incremented on every committed Database write
    // so internal scans over active rows detect recency/status changes without
    // bumping `store_header.generation` for unrelated active output.
    write_sequence: u64,
    attention_owners:
        std::collections::HashMap<String, crate::runtime::observed_status::AttentionOwner>,
}
impl Database {
    // Only explicit staging creation may create a file. Open never recreates it.
    fn create(path: &Path, workspace: &str) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        drop(file);
        let init = (|| -> Result<Connection> {
            let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            Self::configure(&conn)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(org_parity::SCHEMA_V4)?;
            tx.execute(
                "INSERT INTO store_header VALUES (1, ?1, ?2, ?3, 0, NULL)",
                rusqlite::params![
                    org_parity::ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                    workspace,
                    uuid::Uuid::new_v4().to_string()
                ],
            )?;
            tx.pragma_update(None, "application_id", APP_ID)?;
            tx.pragma_update(
                None,
                "user_version",
                org_parity::ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            )?;
            tx.commit()?;
            Ok(conn)
        })();
        match init {
            Ok(conn) => Ok(Self {
                conn,
                workspace: workspace.to_owned(),
                history_cursor_instance: uuid::Uuid::new_v4().to_string(),
                write_sequence: 0,
                attention_owners: Default::default(),
            }),
            Err(err) => {
                let _ = std::fs::remove_file(path);
                Err(err)
            }
        }
    }
    fn open(path: &Path, workspace: &str) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        org_parity::SchemaV3ParityStore::validate_opened_connection(&conn, workspace)?;
        Self::configure(&conn)?;
        // Preparing an actual FTS5 query verifies the bundled capability/schema.
        conn.prepare("SELECT id FROM metadata_search WHERE metadata_search MATCH ?1 LIMIT 1")?;
        Ok(Self {
            conn,
            workspace: workspace.to_owned(),
            history_cursor_instance: uuid::Uuid::new_v4().to_string(),
            write_sequence: 0,
            attention_owners: Default::default(),
        })
    }
    pub(super) fn record_committed_write(&mut self) {
        self.write_sequence = self.write_sequence.wrapping_add(1);
    }
    fn opening_identity(&self) -> Result<OpeningIdentity> {
        let (schema, workspace, epoch, generation): (i64, String, String, i64) = self
            .conn
            .query_row(
            "SELECT schema_version,workspace,epoch,generation FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        if schema != org_parity::ORDINARY_ORG_PARITY_SCHEMA_VERSION {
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

    fn create_session(
        &mut self,
        mut document: serde_json::Value,
        worktree: Option<crate::session_archive::ManagedWorktreeRecord>,
    ) -> Result<()> {
        document
            .as_object_mut()
            .ok_or_else(|| StoreError::Invalid("metadata must be an object".into()))?
            .insert("metadataRevision".into(), serde_json::json!("1"));
        self.insert_with_worktree(document, worktree)
    }
    #[cfg(test)]
    fn insert(&mut self, document: serde_json::Value) -> Result<()> {
        self.insert_with_worktree(document, None)
    }
    /// A session and the worktree made for it are saved together or not at all.
    fn insert_with_worktree(
        &mut self,
        document: serde_json::Value,
        worktree: Option<crate::session_archive::ManagedWorktreeRecord>,
    ) -> Result<()> {
        let (document, record) = canonical(document)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if session_id_occupied(&tx, &record.metadata.id)? {
            return Err(StoreError::Conflict);
        }
        persist(&tx, &document, &record)?;
        if let Some(worktree) = worktree {
            org_parity::apply_organization_mutation_in(
                &tx,
                org_parity::OrganizationMutation {
                    id: record.metadata.id.clone(),
                    created_at: record.metadata.created_at.clone(),
                    expected_revision: 0,
                    now: crate::workspace_runtime::iso_now(),
                    intent: org_parity::OrganizationMutationIntent::AttachManagedWorktree {
                        worktree,
                    },
                },
            )?;
        }
        bump_generation(&tx)?;
        tx.commit()?;
        self.record_committed_write();
        self.accepted_attention(&record.metadata);
        Ok(())
    }
    fn get(&self, id: &str) -> Result<Option<serde_json::Value>> {
        let _budget = queries::ReadBudget::new(&self.conn);
        read_document(&self.conn, id, false)
    }
    // Production patches are resolved first and arrive as an internal mutation.
    #[cfg(test)]
    fn patch(&mut self, id: &str, envelope: serde_json::Value) -> Result<serde_json::Value> {
        let patch: crate::metadata::agent_patch::AgentPatchEnvelope =
            serde_json::from_value(envelope)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if patch.patch.touches_worktree_binding()
            && org_parity::session_has_transfer_fence(&tx, id)?
        {
            return Err(StoreError::Conflict);
        }
        let original = read_document(&tx, id, false)?.ok_or(StoreError::Missing)?;
        let mut record: crate::metadata::session_transactions::RevisionedSession =
            serde_json::from_value(original.clone())?;
        if record.revision != patch.metadata_revision {
            return Err(StoreError::Conflict);
        }
        let next = record.revision.next()?;
        let old = serde_json::to_value(&record)?;
        patch
            .patch
            .apply(&mut record.metadata, None)
            .map_err(|e| match e {
                crate::metadata::agent_patch::AgentPatchError::Conflict => StoreError::Conflict,
                crate::metadata::agent_patch::AgentPatchError::Unauthorized => {
                    StoreError::Unauthorized
                }
                crate::metadata::agent_patch::AgentPatchError::BadRequest => {
                    StoreError::Invalid("invalid agent metadata".into())
                }
                crate::metadata::agent_patch::AgentPatchError::Io(e) => StoreError::Io(e),
            })?;
        let scope = patch.patch.scope();
        let now = crate::workspace_runtime::iso_now();
        if scope.attention {
            record.metadata.provenance.attention_updated_at = Some(now.clone());
        }
        if scope.work {
            record.metadata.provenance.work_metadata_updated_at = Some(now);
        }
        record.revision = next;
        let document = merge_known(original, &old, serde_json::to_value(&record)?)?;
        check_size(&document)?;
        persist(&tx, &document, &record)?;
        // No history invalidation for unrelated active output/descriptive changes.
        if record.metadata.lifecycle != "alive" {
            bump_generation(&tx)?;
        }
        tx.commit()?;
        self.record_committed_write();
        if scope.attention {
            self.accepted_attention(&record.metadata);
        }
        Ok(document)
    }
    fn organization_state(&self, id: &str) -> Result<Option<OrganizationRecord>> {
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let Some(document) = read_document(&tx, id, false)? else {
            return Ok(None);
        };
        let (state, organization_revision): (String, String) = tx.query_row(
            "SELECT s.state,coalesce(o.revision,'0') FROM sessions s LEFT JOIN organization o ON o.id=s.id AND o.created_at=s.created_at WHERE s.id=?1 AND s.deleted=0",
            [id], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if !matches!(state.as_str(), "active" | "closed" | "archived" | "unknown") {
            return Err(StoreError::Corrupt);
        }
        crate::metadata::session_transactions::MetadataRevision::try_from(
            organization_revision.clone(),
        )
        .map_err(|_| StoreError::Corrupt)?;
        tx.commit()?;
        Ok(Some(OrganizationRecord {
            document,
            state,
            organization_revision,
        }))
    }
    fn organize(
        &mut self,
        id: &str,
        created: &str,
        revision: &str,
        choice: &str,
    ) -> Result<String> {
        if !matches!(choice, "closed" | "archived") {
            return Err(StoreError::Invalid("active is runtime-derived".into()));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if org_parity::session_has_transfer_fence(&tx, id)? {
            return Err(StoreError::Conflict);
        }
        let state: Option<String> = tx
            .query_row(
                "SELECT state FROM sessions WHERE id=?1 AND created_at=?2 AND deleted=0",
                rusqlite::params![id, created],
                |r| r.get(0),
            )
            .optional()?;
        if !matches!(state.as_deref(), Some("closed" | "archived")) {
            return Err(StoreError::Conflict);
        }
        require_finalized_session(&tx, id, created)?;
        let existing = org_parity::decode_organization_row_on_conn(&tx, id, created)?;
        let current = existing.as_ref().map_or(0_u64, |r| r.revision);
        if current.to_string() != revision {
            return Err(StoreError::Conflict);
        }
        let next_rev = org_parity::checked_next_revision(current)?;
        let now = crate::workspace_runtime::iso_now();
        let was_archived = existing
            .as_ref()
            .is_some_and(|r| r.state == crate::session_archive::SessionState::Archived);
        let next_state = if choice == "archived" {
            crate::session_archive::SessionState::Archived
        } else {
            crate::session_archive::SessionState::Closed
        };
        let (archived_at, restored_at) = match (was_archived, choice == "archived") {
            (true, true) => (
                existing
                    .as_ref()
                    .and_then(|r| r.archived_at.clone())
                    .or_else(|| Some(now.clone())),
                None,
            ),
            (false, true) => (Some(now.clone()), None),
            (true, false) => (None, Some(now.clone())),
            (false, false) => (None, existing.as_ref().and_then(|r| r.restored_at.clone())),
        };
        let next_record = crate::session_archive::OrganizationRecord {
            version: 2,
            session_id: id.to_owned(),
            created_at: created.to_owned(),
            state: next_state,
            favorited: existing.as_ref().is_some_and(|r| r.favorited),
            archived_at,
            restored_at,
            managed_worktree: existing.as_ref().and_then(|r| r.managed_worktree.clone()),
            revision: next_rev,
            changed_at: now,
        };
        let worktree_json = org_parity::validate_record_for_schema_v3(&next_record)?;
        let next = next_rev.to_string();
        tx.execute(
            "INSERT INTO organization (id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               choice=excluded.choice,
               revision=excluded.revision,
               changed_at=excluded.changed_at,
               favorited=excluded.favorited,
               archived_at=excluded.archived_at,
               restored_at=excluded.restored_at,
               managed_worktree=excluded.managed_worktree",
            rusqlite::params![
                id,
                created,
                choice,
                next,
                next_record.changed_at,
                i64::from(next_record.favorited),
                next_record.archived_at,
                next_record.restored_at,
                worktree_json,
            ],
        )?;
        tx.execute(
            "UPDATE sessions SET state=?2, favorited=?3 WHERE id=?1 AND created_at=?4",
            rusqlite::params![id, choice, i64::from(next_record.favorited), created],
        )?;
        bump_generation(&tx)?;
        tx.commit()?;
        self.record_committed_write();
        Ok(next)
    }
    fn apply_organization_mutation(
        &mut self,
        mutation: org_parity::OrganizationMutation,
    ) -> Result<crate::session_archive::OrganizationRecord> {
        let record = org_parity::apply_organization_mutation_on_conn(&mut self.conn, mutation)?;
        self.record_committed_write();
        Ok(record)
    }
    fn effective_organization(
        &self,
        id: &str,
        created_at: &str,
        runtime_active: bool,
    ) -> Result<org_parity::EffectiveOrganizationLookup> {
        org_parity::read_effective_organization_on_conn(&self.conn, id, created_at, runtime_active)
    }
    fn begin_delete(&mut self, request: ManualDeleteRequest) -> Result<()> {
        org_parity_protection::begin_manual_delete_on_conn(&mut self.conn, request)?;
        self.record_committed_write();
        Ok(())
    }
    // Progress is an owner-defined monotonic bit set, never a completion: only
    // complete_delete removes a job, and it checks every required bit itself.
    fn deletion_progress(&mut self, id: &str, created: &str, progress: u8) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<u8> = tx
            .query_row(
                "SELECT progress FROM deletion_jobs WHERE id=?1 AND created_at=?2",
                rusqlite::params![id, created],
                |r| r.get(0),
            )
            .optional()?;
        let current = current.ok_or(StoreError::Conflict)?;
        if current & progress != current
            || progress & !org_parity_protection::DELETE_PROGRESS_ALL_REQUIRED != 0
        {
            return Err(StoreError::Conflict);
        }
        tx.execute(
            "UPDATE deletion_jobs SET progress=?2 WHERE id=?1",
            rusqlite::params![id, progress],
        )?;
        tx.commit()?;
        self.record_committed_write();
        Ok(())
    }
    /// Record every stage and complete, for tests about the job's lifetime.
    #[cfg(test)]
    fn testing_finish_deletion(&mut self, id: &str, created: &str) -> Result<()> {
        self.deletion_progress(id, created, DELETE_PROGRESS_ALL_REQUIRED)?;
        let record = self.deletion_record(id, created)?;
        self.complete_delete(&record.ok_or(StoreError::Missing)?.identity)
            .map(|_| ())
    }
    fn configure(conn: &Connection) -> Result<()> {
        conn.busy_timeout(Duration::from_millis(100))?;
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "synchronous", "EXTRA")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // Overwrites deleted text, which SQLite otherwise leaves in the file.
        conn.query_row("PRAGMA secure_delete=ON", [], |_| Ok(()))?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        let sync: i64 = conn.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        let fk: i64 = conn.pragma_query_value(None, "foreign_keys", |r| r.get(0))?;
        if mode != "delete" || sync != 3 || fk != 1 {
            return Err(StoreError::Unsupported);
        }
        // Use SQLite's own unicode61 tokenizer for query normalization. These
        // per-connection temporary rows never enter the workspace database.
        conn.execute_batch(
            "CREATE VIRTUAL TABLE temp.query_tokens USING fts5(text,tokenize='unicode61');
            CREATE VIRTUAL TABLE temp.query_vocabulary USING fts5vocab(query_tokens,instance);",
        )?;
        Ok(())
    }
}
fn check_size(document: &serde_json::Value) -> Result<()> {
    if serde_json::to_vec(document)?.len() > MAX_RECORD {
        return Err(StoreError::TooLarge);
    }
    Ok(())
}
fn canonical(
    document: serde_json::Value,
) -> Result<(
    serde_json::Value,
    crate::metadata::session_transactions::RevisionedSession,
)> {
    check_size(&document)?;
    let mut record: crate::metadata::session_transactions::RevisionedSession =
        serde_json::from_value(document.clone())?;
    if record.metadata.id.is_empty()
        || record.metadata.id.len() > 256
        || record.metadata.created_at.is_empty()
        || record.metadata.created_at.len() > 256
        || !record
            .metadata
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(StoreError::Invalid("invalid creation identity".into()));
    }
    let old = serde_json::to_value(&record)?;
    record.metadata = crate::metadata::normalize_session_metadata(record.metadata);
    let document = merge_known(document, &old, serde_json::to_value(&record)?)?;
    check_size(&document)?;
    Ok((document, record))
}
fn merge_known(
    original: serde_json::Value,
    old: &serde_json::Value,
    new: serde_json::Value,
) -> Result<serde_json::Value> {
    if !original.is_object() || !old.is_object() || !new.is_object() {
        return Err(StoreError::Invalid("metadata must be an object".into()));
    }
    let mut merged = merge_member(original, old, new);
    let map = merged.as_object_mut().ok_or(StoreError::Corrupt)?;
    for alias in ["harness", "model", "phase", "providerId", "providerLabel"] {
        map.remove(alias);
    }
    Ok(merged)
}
fn merge_member(
    original: serde_json::Value,
    old: &serde_json::Value,
    new: serde_json::Value,
) -> serde_json::Value {
    use serde_json::Value;
    match (original, old, new) {
        (Value::Object(mut original), Value::Object(old), Value::Object(mut new)) => {
            // Update/remove only known members, retaining unknown siblings at
            // every object depth rather than replacing a complete typed object.
            for (key, old_value) in old {
                if let Some(new_value) = new.remove(key) {
                    let original_value = original.remove(key).unwrap_or(Value::Null);
                    original.insert(
                        key.clone(),
                        merge_member(original_value, old_value, new_value),
                    );
                } else {
                    original.remove(key);
                }
            }
            original.extend(new);
            Value::Object(original)
        }
        // Unrelated patches retain extension members in typed list entries.
        // Explicit list replacement owns that complete scope.
        (original @ Value::Array(_), Value::Array(old), Value::Array(new)) if old == &new => {
            original
        }
        (_, _, new) => new,
    }
}
// A deletion hides the session from readers but keeps its ID until cleanup.
fn session_id_occupied(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM sessions WHERE id=?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

pub(super) fn read_document(
    conn: &Connection,
    id: &str,
    deleted: bool,
) -> Result<Option<serde_json::Value>> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT metadata,created_at,revision FROM sessions WHERE id=?1 AND deleted=?2",
            rusqlite::params![id, deleted],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(bytes, created, revision)| {
        if bytes.len() > MAX_RECORD {
            return Err(StoreError::TooLarge);
        }
        let document: serde_json::Value = serde_json::from_str(&bytes)?;
        let record: crate::metadata::session_transactions::RevisionedSession =
            serde_json::from_value(document.clone())?;
        if record.metadata.id != id
            || record.metadata.created_at != created
            || String::from(record.revision) != revision
        {
            return Err(StoreError::Corrupt);
        }
        Ok(document)
    })
    .transpose()
}
// Archived is an independent organization choice and can outlive a producer's
// lifecycle regression. Validate canonical finalization inside the mutation's
// transaction; an indexed history state is not proof of a completed close.
fn require_finalized_session(conn: &Connection, id: &str, created: &str) -> Result<()> {
    let document = read_document(conn, id, false)?.ok_or(StoreError::Conflict)?;
    let record: crate::metadata::session_transactions::RevisionedSession =
        serde_json::from_value(document)?;
    if record.metadata.created_at != created || recorded_state(&record.metadata) != "closed" {
        return Err(StoreError::Conflict);
    }
    Ok(())
}
fn recorded_state(meta: &crate::metadata::SessionMetadata) -> &'static str {
    if matches!(meta.status.as_str(), "ended" | "killed" | "error")
        && meta.lifecycle == "dead"
        && meta.lifecycle_phase == "ended"
    {
        "closed"
    } else if meta.lifecycle == "alive"
        || matches!(
            (meta.lifecycle.as_str(), meta.lifecycle_phase.as_str()),
            ("creating", "creating") | ("stopping", "ending")
        )
    {
        "active"
    } else {
        "unknown"
    }
}
fn recency(meta: &crate::metadata::SessionMetadata) -> i64 {
    [
        meta.last_output_at.as_deref(),
        Some(meta.last_activity.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter_map(|s| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.timestamp_micros())
    })
    .max()
    .or_else(|| {
        chrono::DateTime::parse_from_rfc3339(&meta.created_at)
            .ok()
            .map(|t| t.timestamp_micros())
    })
    .unwrap_or(i64::MIN)
}
fn persist(
    conn: &Connection,
    document: &serde_json::Value,
    record: &crate::metadata::session_transactions::RevisionedSession,
) -> Result<()> {
    let m = &record.metadata;
    let state: String = conn
        .query_row(
            "SELECT choice FROM organization WHERE id=?1 AND created_at=?2",
            rusqlite::params![m.id, m.created_at],
            |r| r.get(0),
        )
        .optional()?
        .filter(|choice: &String| choice == "archived")
        .unwrap_or_else(|| recorded_state(m).into());
    let native = document
        .pointer("/resume/harnessSessionId")
        .and_then(|s| s.as_str())
        .unwrap_or("");
    // An explicit indexed key survives VACUUM and avoids scanning FTS5's
    // UNINDEXED text identity during every live update.
    let search_rowid: Option<i64> = conn
        .query_row(
            "SELECT search_rowid FROM sessions WHERE id=?1",
            [&m.id],
            |r| r.get(0),
        )
        .optional()?;
    let search_rowid = match search_rowid {
        Some(key) => key,
        None => {
            let last: i64 = conn.query_row(
                "SELECT coalesce(max(search_rowid),0) FROM sessions",
                [],
                |r| r.get(0),
            )?;
            last.checked_add(1)
                .ok_or_else(|| StoreError::Invalid("search identity exhausted".into()))?
        }
    };
    // Retention keeps the existing lastActivity-only eligibility policy.
    // History recency has separate output/creation fallbacks and cannot own it.
    let retention_at = chrono::DateTime::parse_from_rfc3339(&m.last_activity)
        .ok()
        .map(|t| t.timestamp_micros());
    conn.execute("INSERT INTO sessions(id,created_at,revision,metadata,state,harness,model,repository,branch,native_id,outcome,recency,title,summary,search_rowid,retention_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
        ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,metadata=excluded.metadata,state=excluded.state,harness=excluded.harness,model=excluded.model,repository=excluded.repository,branch=excluded.branch,native_id=excluded.native_id,outcome=excluded.outcome,recency=excluded.recency,title=excluded.title,summary=excluded.summary,retention_at=excluded.retention_at",
        rusqlite::params![m.id,m.created_at,String::from(record.revision.clone()),serde_json::to_string(document)?,state,m.harness,m.model,m.repo_root,m.branch,native,m.terminal_outcome,recency(m),m.label,m.summary,search_rowid,retention_at])?;
    conn.execute("DELETE FROM metadata_search WHERE rowid=?1", [search_rowid])?;
    conn.execute("INSERT INTO metadata_search(rowid,id,title,summary,repository,branch,native_id) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        rusqlite::params![search_rowid,m.id,m.label,m.summary,m.repo_root,m.branch,native])?;
    Ok(())
}
fn bump_generation(conn: &Connection) -> Result<()> {
    if conn.execute(
        "UPDATE store_header SET generation=generation+1 WHERE generation<9223372036854775807",
        [],
    )? != 1
    {
        return Err(StoreError::Invalid("history generation exhausted".into()));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn document(id: &str) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Before",
            "/workspace",
            "running",
            "2026-01-01T00:00:00Z",
            "2026-01-02T00:00:00Z",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        let mut value = serde_json::to_value(meta).unwrap();
        value["futureExtension"] = serde_json::json!({"nested":[1,true,"keep"]});
        value
    }
    #[test]
    fn reopen_rejects_missing_corrupt_foreign_and_future_stores_without_recreation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        assert!(Database::open(&path, "/workspace").is_err());
        assert!(!path.exists());
        drop(Database::create(&path, "/workspace").unwrap());
        assert!(matches!(
            Database::open(&path, "/foreign"),
            Err(StoreError::Conflict)
        ));
        let c = Connection::open(&path).unwrap();
        c.execute("UPDATE store_header SET schema_version=2", [])
            .unwrap();
        drop(c);
        assert!(matches!(
            Database::open(&path, "/workspace"),
            Err(StoreError::Unsupported)
        ));
        std::fs::write(&path, b"corrupt retained data").unwrap();
        assert!(matches!(
            Database::open(&path, "/workspace"),
            Err(StoreError::Corrupt)
        ));
        assert_eq!(std::fs::read(path).unwrap(), b"corrupt retained data");
    }
    #[test]
    fn checked_patch_preserves_extensions_identity_and_latest_record_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        db.insert(document("one")).unwrap();
        assert!(matches!(
            db.insert(document("one")),
            Err(StoreError::Conflict)
        ));
        let patch = serde_json::json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"new summary"}}});
        let result = db.patch("one", patch.clone()).unwrap();
        assert_eq!(result["metadataRevision"], "1");
        assert_eq!(result["summary"], "new summary");
        assert_eq!(result["createdAt"], "2026-01-01T00:00:00Z");
        assert_eq!(
            result["futureExtension"],
            serde_json::json!({"nested":[1,true,"keep"]})
        );
        assert!(matches!(db.patch("one", patch), Err(StoreError::Conflict)));
        drop(db);
        let db = Database::open(&path, "/workspace").unwrap();
        assert_eq!(db.get("one").unwrap().unwrap(), result);
        assert!(db.get("missing").unwrap().is_none());
    }
    #[test]
    fn source_conflict_and_revision_exhaustion_leave_canonical_record_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut original = document("user");
        original["summarySource"] = serde_json::json!("user");
        db.insert(original).unwrap();
        let before = db.get("user").unwrap();
        let patch = serde_json::json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"replace"}}});
        assert!(matches!(db.patch("user", patch), Err(StoreError::Conflict)));
        assert_eq!(db.get("user").unwrap(), before);
        let mut max = document("max");
        max["metadataRevision"] = serde_json::json!("18446744073709551615");
        db.insert(max).unwrap();
        let before = db.get("max").unwrap();
        assert!(db.patch("max",serde_json::json!({"metadataRevision":"18446744073709551615","patch":{"agentMetadata":{"summary":"replace"}}})).is_err());
        assert_eq!(db.get("max").unwrap(), before);
    }
    #[test]
    fn record_limit_rejects_oversize_without_truncating_valid_content() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = document("large");
        value["futureExtension"] = serde_json::json!("é".repeat(400_000));
        db.insert(value).unwrap();
        let before = db.get("large").unwrap().unwrap();
        assert_eq!(before["futureExtension"].as_str().unwrap().len(), 800_000);
        let mut too_large = document("oversize");
        too_large["futureExtension"] = serde_json::json!("x".repeat(MAX_RECORD));
        assert!(matches!(db.insert(too_large), Err(StoreError::TooLarge)));
        assert!(db.get("oversize").unwrap().is_none());
    }
    pub(super) fn closed_document(id: &str) -> serde_json::Value {
        let mut value = document(id);
        value["status"] = serde_json::json!("ended");
        value["lifecycle"] = serde_json::json!("dead");
        value["lifecyclePhase"] = serde_json::json!("ended");
        value
    }
    pub(super) fn managed_worktree() -> crate::session_archive::ManagedWorktreeRecord {
        crate::session_archive::ManagedWorktreeRecord {
            root: "/work/trees/feature".into(),
            common_dir: "/work/repo/.git".into(),
            branch: "feature".into(),
            base_ref: "main".into(),
            cleanup_status: crate::session_archive::ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: vec![],
        }
    }
    #[test]
    fn delete_refuses_unsettled_managed_worktree_until_it_is_recorded_removed() {
        use crate::session_archive::ManagedWorktreeCleanupStatus as Status;
        use org_parity::OrganizationMutationIntent as Intent;
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let created = "2026-01-01T00:00:00Z";
        db.insert(closed_document("owned")).unwrap();
        let update = |cleanup_status| Intent::UpdateManagedWorktreeCleanup {
            cleanup_status,
            cleanup_note: Some("note".into()),
        };
        let steps = [
            Intent::AttachManagedWorktree {
                worktree: managed_worktree(),
            },
            update(Status::RetainedDirty),
            update(Status::RemovalFailed),
            update(Status::Removed),
        ];
        let last = steps.len() - 1;
        for (index, intent) in steps.into_iter().enumerate() {
            db.apply_organization_mutation(org_parity::OrganizationMutation {
                id: "owned".into(),
                created_at: created.into(),
                expected_revision: index as u64,
                now: "2026-01-02T00:00:00Z".into(),
                intent,
            })
            .unwrap();
            let revision = (index + 1).to_string();
            let result = db.begin_delete(testing_delete_request("owned", created, "0", &revision));
            if index == last {
                result.unwrap();
            } else {
                // The caller must bring the cleanup outcome with it.
                assert!(matches!(result, Err(StoreError::Invalid(_))));
                assert!(db.pending_deletions(None, 1).unwrap().jobs.is_empty());
                assert!(db.get("owned").unwrap().is_some());
            }
        }
    }
    #[test]
    fn organization_uses_checked_identity_revision_and_close_first_preconditions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        db.insert(document("live")).unwrap();
        db.insert(closed_document("old")).unwrap();
        assert!(db
            .organize("live", "2026-01-01T00:00:00Z", "0", "archived")
            .is_err());
        assert!(db
            .organize("old", "other-creation", "0", "archived")
            .is_err());
        assert_eq!(
            db.organize("old", "2026-01-01T00:00:00Z", "0", "archived")
                .unwrap(),
            "1"
        );
        assert!(matches!(
            db.organize("old", "2026-01-01T00:00:00Z", "0", "closed"),
            Err(StoreError::Conflict)
        ));
        drop(db);
        let mut db = Database::open(&path, "/workspace").unwrap();
        assert_eq!(
            db.conn
                .query_row("SELECT state FROM sessions WHERE id='old'", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "archived"
        );
        assert_eq!(
            db.organize("old", "2026-01-01T00:00:00Z", "1", "closed")
                .unwrap(),
            "2"
        );
    }
    /// The words must be gone from the file, not only from the lists and searches.
    #[test]
    fn deleted_text_leaves_the_database_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        for index in 0..200 {
            db.insert(document(&format!("other-{index:03}"))).unwrap();
        }
        let mut secret = closed_document("secret-id");
        secret["label"] = "quokkatitle".into();
        secret["summary"] = "wombatsummary ".repeat(400).into();
        db.insert(secret.clone()).unwrap();
        let in_file = |word: &str| {
            let bytes = std::fs::read(&path).unwrap();
            bytes
                .windows(word.len())
                .any(|part| part == word.as_bytes())
        };
        // The search index shares the start of a word with its neighbor.
        assert!(in_file("quokka") && in_file("wombat"));

        let created = secret["createdAt"].as_str().unwrap();
        db.begin_delete(testing_delete_request("secret-id", created, "0", "0"))
            .unwrap();
        db.testing_finish_deletion("secret-id", created).unwrap();
        for word in ["quokka", "wombat", "secret-id"] {
            assert!(!in_file(word), "{word} is still in the file");
        }
    }

    #[test]
    fn tombstone_hides_history_and_deletion_progress_cannot_touch_reused_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        db.insert(closed_document("old")).unwrap();
        assert!(db
            .begin_delete(testing_delete_request("old", "other", "0", "0"))
            .is_err());
        db.begin_delete(testing_delete_request(
            "old",
            "2026-01-01T00:00:00Z",
            "0",
            "0",
        ))
        .unwrap();
        assert!(db.get("old").unwrap().is_none());
        assert!(matches!(
            db.insert(document("old")),
            Err(StoreError::Conflict)
        ));
        assert!(db.deletion_progress("old", "other", 33).is_err());
        db.deletion_progress("old", "2026-01-01T00:00:00Z", 35)
            .unwrap();
        drop(db);
        let mut db = Database::open(&path, "/workspace").unwrap();
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT progress FROM deletion_jobs WHERE id='old'",
                    [],
                    |r| r.get::<_, u8>(0)
                )
                .unwrap(),
            35
        );
        assert!(db
            .deletion_progress("old", "2026-01-01T00:00:00Z", 33)
            .is_err());
        db.testing_finish_deletion("old", "2026-01-01T00:00:00Z")
            .unwrap();
        db.insert(document("old")).unwrap();
        assert!(db
            .testing_finish_deletion("old", "2026-01-01T00:00:00Z")
            .is_err());
        assert!(db.get("old").unwrap().is_some());
    }
    #[test]
    fn failed_transaction_rolls_back_canonical_search_and_generation() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        db.conn
            .execute("UPDATE store_header SET generation=9223372036854775807", [])
            .unwrap();
        assert!(db.insert(closed_document("rollback")).is_err());
        assert!(db.get("rollback").unwrap().is_none());
        assert_eq!(
            db.conn
                .query_row("SELECT count(*) FROM metadata_search", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn busy_and_disk_full_are_explicit_and_cannot_acknowledge_failed_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        db.insert(document("retained")).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let start = std::time::Instant::now();
        assert!(matches!(db.insert(document("busy")), Err(StoreError::Busy)));
        assert!(start.elapsed() < Duration::from_secs(2));
        other.execute_batch("ROLLBACK").unwrap();
        assert!(db.get("busy").unwrap().is_none());
        let pages: i64 = db
            .conn
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        db.conn
            .pragma_update(None, "max_page_count", pages)
            .unwrap();
        let mut big = document("full");
        big["futureExtension"] = serde_json::json!("x".repeat(500_000));
        assert!(matches!(db.insert(big), Err(StoreError::DiskFull)));
        assert!(db.get("full").unwrap().is_none());
        assert!(db.get("retained").unwrap().is_some());
    }
    #[test]
    fn invalid_or_unbounded_creation_preconditions_cannot_enter_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = document("bad");
        value["createdAt"] = serde_json::json!("x".repeat(9000));
        assert!(db.insert(value).is_err());
        assert!(db.insert(document("../escape")).is_err());
    }
    #[test]
    fn explicit_archived_delete_checks_organization_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        db.insert(closed_document("archived")).unwrap();
        db.organize("archived", "2026-01-01T00:00:00Z", "0", "archived")
            .unwrap();
        assert!(db
            .begin_delete(testing_delete_request(
                "archived",
                "2026-01-01T00:00:00Z",
                "0",
                "0"
            ))
            .is_err());
        db.begin_delete(testing_delete_request(
            "archived",
            "2026-01-01T00:00:00Z",
            "0",
            "1",
        ))
        .unwrap();
    }
    #[test]
    fn live_patch_search_maintenance_does_not_scan_historical_rows() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut measurements = Vec::new();
        for (end, revision) in [(100, "0"), (1000, "1")] {
            let start = if end == 100 { 0 } else { 100 };
            for i in start..end {
                db.insert(document(&format!("row-{i}"))).unwrap();
            }
            let steps = Arc::new(AtomicUsize::new(0));
            let counter = steps.clone();
            db.conn
                .progress_handler(
                    1,
                    Some(move || {
                        counter.fetch_add(1, Ordering::Relaxed);
                        false
                    }),
                )
                .unwrap();
            db.patch("row-0",serde_json::json!({"metadataRevision":revision,"patch":{"agentMetadata":{"summary":"same summary"}}})).unwrap();
            db.conn.progress_handler(0, None::<fn() -> bool>).unwrap();
            measurements.push(steps.load(Ordering::Relaxed));
        }
        eprintln!("search maintenance VM steps at 100/1000 records: {measurements:?}");
        assert!(
            measurements[1] < measurements[0] * 3,
            "search maintenance grew with history: {measurements:?}"
        );
    }
    #[test]
    fn nested_unknown_metadata_survives_normalization_and_unrelated_patch() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = document("nested");
        value["resume"] = serde_json::json!({"state":"available","preferredStrategy":"exact","harnessSessionId":"native-one","latestFallback":false,"futureNative":{"version":2,"keep":[1,2,3]}});
        value["resumeOptions"] = serde_json::json!([{"strategy":"exact","label":"Exact","available":true,"preferred":true,"futureOption":{"keep":true}}]);
        db.insert(value).unwrap();
        assert_eq!(
            db.get("nested").unwrap().unwrap()["resumeOptions"][0]["futureOption"],
            serde_json::json!({"keep":true})
        );
        assert_eq!(
            db.get("nested").unwrap().unwrap()["resume"]["futureNative"],
            serde_json::json!({"version":2,"keep":[1,2,3]})
        );
        let changed=db.patch("nested",serde_json::json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"new summary"}}})).unwrap();
        assert_eq!(
            changed["resumeOptions"][0]["futureOption"],
            serde_json::json!({"keep":true})
        );
        assert_eq!(
            changed["resume"]["futureNative"],
            serde_json::json!({"version":2,"keep":[1,2,3]})
        );
    }
    #[test]
    fn initializes_durable_workspace_store_without_touching_legacy_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let _db = Database::create(&path, "/workspace").unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        let header: (i64, String, String, i64) = conn
            .query_row(
                "SELECT schema_version, workspace, epoch, generation FROM store_header",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(header.0, org_parity::ORDINARY_ORG_PARITY_SCHEMA_VERSION);
        assert_eq!(header.1, "/workspace");
        assert!(uuid::Uuid::parse_str(&header.2).is_ok());
        assert_eq!(header.3, 0);
        assert!(!dir.path().join("format.json").exists());
        assert!(!dir.path().join("sessions").exists());
    }
    #[test]
    fn organize_preserves_retention_timestamps_on_same_choice_calls() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let created = "2026-01-01T00:00:00Z";
        db.insert(closed_document("retention-org")).unwrap();

        // Redundant closed organize on a never-archived session must not stamp restored_at.
        let rev1 = db
            .organize("retention-org", created, "0", "closed")
            .unwrap();
        assert_eq!(rev1, "1");
        let view1 = match db
            .effective_organization("retention-org", created, false)
            .unwrap()
        {
            org_parity::EffectiveOrganizationLookup::Known(v) => v,
            org_parity::EffectiveOrganizationLookup::SessionMissing => panic!("session missing"),
        };
        assert_eq!(
            view1.effective_state,
            crate::session_archive::SessionState::Closed
        );
        assert_eq!(view1.stored_archived_at, None);
        assert_eq!(view1.restored_at, None);

        // Genuine Archive at an earlier timestamp sets archived_at; a redundant archived organize
        // must preserve that earlier archived_at rather than resetting the deletion clock.
        let archived_ts = "2026-01-02T00:00:00Z";
        db.apply_organization_mutation(org_parity::OrganizationMutation {
            id: "retention-org".into(),
            created_at: created.into(),
            expected_revision: 1,
            now: archived_ts.into(),
            intent: org_parity::OrganizationMutationIntent::Archive { cleanup: None },
        })
        .unwrap();
        let rev3 = db
            .organize("retention-org", created, "2", "archived")
            .unwrap();
        assert_eq!(rev3, "3");
        let view3 = match db
            .effective_organization("retention-org", created, false)
            .unwrap()
        {
            org_parity::EffectiveOrganizationLookup::Known(v) => v,
            org_parity::EffectiveOrganizationLookup::SessionMissing => panic!("session missing"),
        };
        assert_eq!(
            view3.effective_state,
            crate::session_archive::SessionState::Archived
        );
        assert_eq!(view3.stored_archived_at.as_deref(), Some(archived_ts));
        assert_eq!(view3.restored_at, None);

        // Genuine Restore via organize clears archived_at and stamps restored_at.
        let rev4 = db
            .organize("retention-org", created, "3", "closed")
            .unwrap();
        assert_eq!(rev4, "4");
        let view4 = match db
            .effective_organization("retention-org", created, false)
            .unwrap()
        {
            org_parity::EffectiveOrganizationLookup::Known(v) => v,
            org_parity::EffectiveOrganizationLookup::SessionMissing => panic!("session missing"),
        };
        assert_eq!(
            view4.effective_state,
            crate::session_archive::SessionState::Closed
        );
        assert_eq!(view4.stored_archived_at, None);
        assert!(view4.restored_at.is_some());

        // Archive then Restore at an explicit earlier timestamp, then redundant closed organize:
        // restored_at must stay pinned to the genuine restore time without re-arming grace.
        let rev5 = db
            .organize("retention-org", created, "4", "archived")
            .unwrap();
        assert_eq!(rev5, "5");
        let restored_ts = "2026-01-05T00:00:00Z";
        db.apply_organization_mutation(org_parity::OrganizationMutation {
            id: "retention-org".into(),
            created_at: created.into(),
            expected_revision: 5,
            now: restored_ts.into(),
            intent: org_parity::OrganizationMutationIntent::Restore,
        })
        .unwrap();
        let rev7 = db
            .organize("retention-org", created, "6", "closed")
            .unwrap();
        assert_eq!(rev7, "7");
        let view7 = match db
            .effective_organization("retention-org", created, false)
            .unwrap()
        {
            org_parity::EffectiveOrganizationLookup::Known(v) => v,
            org_parity::EffectiveOrganizationLookup::SessionMissing => panic!("session missing"),
        };
        assert_eq!(
            view7.effective_state,
            crate::session_archive::SessionState::Closed
        );
        assert_eq!(view7.stored_archived_at, None);
        assert_eq!(view7.restored_at.as_deref(), Some(restored_ts));
    }
}

#[cfg(test)]
pub(crate) fn testing_managed_worktree_mutation(
    id: &str,
    created: &str,
) -> org_parity::OrganizationMutation {
    testing_attach_worktree(id, created, tests::managed_worktree())
}
#[cfg(test)]
pub(crate) fn testing_attach_worktree(
    id: &str,
    created: &str,
    worktree: crate::session_archive::ManagedWorktreeRecord,
) -> org_parity::OrganizationMutation {
    org_parity::OrganizationMutation {
        id: id.into(),
        created_at: created.into(),
        expected_revision: 0,
        now: "2026-01-02T00:00:00Z".into(),
        intent: org_parity::OrganizationMutationIntent::AttachManagedWorktree { worktree },
    }
}

/// Delete admission for a finalized session with no unsettled worktree.
#[cfg(test)]
fn testing_delete_request(
    id: &str,
    created: &str,
    revision: &str,
    organization_revision: &str,
) -> ManualDeleteRequest {
    ManualDeleteRequest {
        id: id.into(),
        created_at: created.into(),
        expected_metadata_revision: revision.into(),
        expected_organization_revision: organization_revision.parse().unwrap(),
        runtime_active: false,
        now: "2026-01-02T00:00:00Z".into(),
        worktree_outcome: None,
    }
}

#[cfg(test)]
mod attention_parity_tests;
#[cfg(test)]
mod close_first_tests;

mod observation_sources;
pub(crate) use observation_sources::ObservationSource;
