//! Private bounded internal-inventory reads for startup reconciliation,
//! recommendation orphan scrubbing, conflict analysis, and Taskmaster aggregates.
//!
//! These queries are strictly internal and never replace UI display pages with a
//! complete workspace inventory, nor do they enable format-2 production cutover.

use super::*;
use crate::metadata::session_transactions::MetadataRevision;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};

pub(crate) const INTERNAL_CHUNK_MAX_ROWS: usize = 256;
pub(crate) const INTERNAL_PAGE_MAX_BYTES: usize = 256 * 1024;
pub(crate) const INTERNAL_INVENTORY_MAX_ROWS: usize = 16_384;
pub(crate) const MEMBERSHIP_BATCH_MAX_IDS: usize = 256;
pub(crate) const RETAINED_MEMBERSHIP_MAX_IDS: usize = 16_384;

const UNRESOLVED_FILTER_TAG: &str = "unresolved_lifecycle";

/// Validated snapshot identity binding chunked internal reads to one exact store
/// opening, workspace, history generation, committed-write sequence, and SQLite
/// cross-connection `PRAGMA data_version`. Deliberately not `Deserialize`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InventorySnapshotScope {
    epoch: String,
    opening_instance: String,
    workspace_sha256: String,
    generation: i64,
    write_sequence: u64,
    data_version: i64,
}

impl InventorySnapshotScope {
    pub(crate) fn opening(&self) -> OpeningIdentity {
        OpeningIdentity {
            epoch: self.epoch.clone(),
        }
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation
    }

    pub(crate) fn workspace_sha256(&self) -> &str {
        &self.workspace_sha256
    }
}

/// Opaque keyset cursor for chunked internal inventory queries. Deliberately not
/// `Deserialize`: callers can only continue with a cursor produced by this store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InternalCursor {
    scope: InventorySnapshotScope,
    filter_tag: String,
    recency: i64,
    id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InternalSessionState {
    Active,
    Closed,
    Archived,
    Unknown,
}

impl InternalSessionState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Closed => "closed",
            Self::Archived => "archived",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InternalInventoryFilter {
    All,
    Unarchived,
    State(InternalSessionState),
}

impl InternalInventoryFilter {
    const fn tag(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Unarchived => "unarchived",
            Self::State(InternalSessionState::Active) => "state:active",
            Self::State(InternalSessionState::Closed) => "state:closed",
            Self::State(InternalSessionState::Archived) => "state:archived",
            Self::State(InternalSessionState::Unknown) => "state:unknown",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InternalInventoryQuery {
    pub(crate) filter: InternalInventoryFilter,
    pub(crate) limit: usize,
    pub(crate) cursor: Option<InternalCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnresolvedLifecycleCandidate {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) revision: String,
    pub(crate) state: String,
    pub(crate) status: String,
    pub(crate) lifecycle: String,
    pub(crate) lifecycle_phase: String,
    pub(crate) recency: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnresolvedLifecyclePage {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) candidates: Vec<UnresolvedLifecycleCandidate>,
    pub(crate) cursor: Option<InternalCursor>,
    pub(crate) has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceInventoryCounts {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) active: u64,
    pub(crate) closed: u64,
    pub(crate) archived: u64,
    pub(crate) unknown: u64,
    pub(crate) total: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MembershipBatch {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) existing_ids: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RetainedMembership {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) existing_ids: HashSet<String>,
    pub(crate) missing_ids: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InternalSessionRecord {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) revision: String,
    pub(crate) organization_revision: String,
    pub(crate) state: String,
    pub(crate) status: String,
    pub(crate) lifecycle: String,
    pub(crate) lifecycle_phase: String,
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) native_id: Option<String>,
    pub(crate) recency: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InternalInventoryPage {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) rows: Vec<InternalSessionRecord>,
    pub(crate) cursor: Option<InternalCursor>,
    pub(crate) has_more: bool,
}

#[derive(Debug)]
pub(crate) struct InternalInventorySnapshot {
    pub(crate) scope: InventorySnapshotScope,
    pub(crate) rows: Vec<InternalSessionRecord>,
}

pub(crate) fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn valid_created_at(created_at: &str) -> bool {
    !created_at.is_empty() && created_at.len() <= 256
}

fn valid_revision(revision: &str) -> bool {
    MetadataRevision::try_from(revision.to_owned()).is_ok()
}

fn valid_stored_state(state: &str) -> bool {
    matches!(state, "active" | "closed" | "archived" | "unknown")
}

fn read_snapshot_scope(
    conn: &Connection,
    expected_workspace: &str,
    opening_instance: &str,
    write_sequence: u64,
) -> Result<InventorySnapshotScope> {
    let (schema_version, stored_workspace, epoch, generation): (i64, String, String, i64) = conn
        .query_row(
        "SELECT schema_version, workspace, epoch, generation FROM store_header WHERE singleton=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    if schema_version != super::org_parity::ORDINARY_ORG_PARITY_SCHEMA_VERSION {
        return Err(StoreError::Unsupported);
    }
    if stored_workspace != expected_workspace {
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
    let data_version: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
    Ok(InventorySnapshotScope {
        epoch,
        opening_instance: opening_instance.to_owned(),
        workspace_sha256: hex::encode(Sha256::digest(stored_workspace.as_bytes())),
        generation,
        write_sequence,
        data_version,
    })
}

fn validate_cursor(
    cursor: &InternalCursor,
    scope: &InventorySnapshotScope,
    expected_filter_tag: &str,
) -> Result<()> {
    if cursor.scope != *scope
        || cursor.filter_tag != expected_filter_tag
        || !valid_session_id(&cursor.id)
    {
        return Err(StoreError::Conflict);
    }
    Ok(())
}

fn require_text_field(value: Option<String>) -> Result<String> {
    match value {
        Some(text) if !text.is_empty() => Ok(text),
        _ => Err(StoreError::Corrupt),
    }
}

fn trim_rows_to_page_budget<T: Serialize>(
    rows: &mut Vec<T>,
    scope: &InventorySnapshotScope,
    filter_tag: &str,
    has_more: bool,
    key_of: impl Fn(&T) -> (i64, String),
    envelope_bytes: impl Fn(&[T], Option<&InternalCursor>, bool) -> Result<usize>,
) -> Result<Option<InternalCursor>> {
    if !has_more {
        if envelope_bytes(rows, None, false)? > INTERNAL_PAGE_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        return Ok(None);
    }
    loop {
        let last = rows.last().ok_or(StoreError::TooLarge)?;
        let (recency, id) = key_of(last);
        let cursor = InternalCursor {
            scope: scope.clone(),
            filter_tag: filter_tag.to_owned(),
            recency,
            id,
        };
        if envelope_bytes(rows, Some(&cursor), true)? <= INTERNAL_PAGE_MAX_BYTES {
            return Ok(Some(cursor));
        }
        rows.pop().ok_or(StoreError::TooLarge)?;
    }
}

fn parse_unresolved_row(row: &rusqlite::Row<'_>) -> Result<UnresolvedLifecycleCandidate> {
    let id: String = row.get(0)?;
    let created_at: String = row.get(1)?;
    let revision: String = row.get(2)?;
    let state: String = row.get(3)?;
    let status = require_text_field(row.get(4)?)?;
    let lifecycle = require_text_field(row.get(5)?)?;
    let lifecycle_phase = require_text_field(row.get(6)?)?;
    let recency: i64 = row.get(7)?;
    if !valid_session_id(&id)
        || !valid_created_at(&created_at)
        || !valid_revision(&revision)
        || !matches!(state.as_str(), "active" | "unknown")
    {
        return Err(StoreError::Corrupt);
    }
    Ok(UnresolvedLifecycleCandidate {
        id,
        created_at,
        revision,
        state,
        status,
        lifecycle,
        lifecycle_phase,
        recency,
    })
}

fn parse_internal_session_row(row: &rusqlite::Row<'_>) -> Result<InternalSessionRecord> {
    let id: String = row.get(0)?;
    let created_at: String = row.get(1)?;
    let revision: String = row.get(2)?;
    let organization_revision: String = row.get(3)?;
    let state: String = row.get(4)?;
    let status = require_text_field(row.get(5)?)?;
    let lifecycle = require_text_field(row.get(6)?)?;
    let lifecycle_phase = require_text_field(row.get(7)?)?;
    let harness: String = row.get(8)?;
    let model: String = row.get(9)?;
    let repository: Option<String> = row.get(10)?;
    let branch: Option<String> = row.get(11)?;
    let native_id = row
        .get::<_, Option<String>>(12)?
        .filter(|value| !value.is_empty());
    let recency: i64 = row.get(13)?;
    if !valid_session_id(&id)
        || !valid_created_at(&created_at)
        || !valid_revision(&revision)
        || !valid_revision(&organization_revision)
        || !valid_stored_state(&state)
    {
        return Err(StoreError::Corrupt);
    }
    Ok(InternalSessionRecord {
        id,
        created_at,
        revision,
        organization_revision,
        state,
        status,
        lifecycle,
        lifecycle_phase,
        harness,
        model,
        repository,
        branch,
        native_id,
        recency,
    })
}

fn unresolved_lifecycle_sql(has_cursor: bool) -> String {
    let cursor_clause = if has_cursor {
        " AND (recency, id) < (?, ?)"
    } else {
        ""
    };
    format!(
        "SELECT id, created_at, revision, state, status, lifecycle, lifecycle_phase, recency \
         FROM ( \
           SELECT * FROM ( \
             SELECT id, created_at, revision, state, \
                    json_extract(metadata, '$.status') AS status, \
                    json_extract(metadata, '$.lifecycle') AS lifecycle, \
                    json_extract(metadata, '$.lifecyclePhase') AS lifecycle_phase, \
                    recency \
             FROM sessions \
             WHERE deleted = 0 AND state = 'active'{cursor_clause} \
             ORDER BY recency DESC, id DESC LIMIT ? \
           ) \
           UNION ALL \
           SELECT * FROM ( \
             SELECT id, created_at, revision, state, \
                    json_extract(metadata, '$.status') AS status, \
                    json_extract(metadata, '$.lifecycle') AS lifecycle, \
                    json_extract(metadata, '$.lifecyclePhase') AS lifecycle_phase, \
                    recency \
             FROM sessions \
             WHERE deleted = 0 AND state = 'unknown'{cursor_clause} \
             ORDER BY recency DESC, id DESC LIMIT ? \
           ) \
         ) \
         ORDER BY recency DESC, id DESC LIMIT ?"
    )
}

fn internal_inventory_sql(filter: InternalInventoryFilter, has_cursor: bool) -> String {
    let cursor_clause = if has_cursor {
        " AND (s.recency, s.id) < (?, ?)"
    } else {
        ""
    };
    let arm_select = |state_predicate: &str| {
        format!(
            "SELECT s.id, s.created_at, s.revision, coalesce(o.revision, '0') AS org_revision, \
                    s.state, \
                    json_extract(s.metadata, '$.status') AS status, \
                    json_extract(s.metadata, '$.lifecycle') AS lifecycle, \
                    json_extract(s.metadata, '$.lifecyclePhase') AS lifecycle_phase, \
                    s.harness, s.model, s.repository, s.branch, s.native_id, s.recency \
             FROM sessions s \
             LEFT JOIN organization o ON o.id = s.id AND o.created_at = s.created_at \
             WHERE s.deleted = 0{state_predicate}{cursor_clause} \
             ORDER BY s.recency DESC, s.id DESC LIMIT ?"
        )
    };
    match filter {
        InternalInventoryFilter::All => arm_select(""),
        InternalInventoryFilter::State(_) => arm_select(" AND s.state = ?"),
        InternalInventoryFilter::Unarchived => {
            let active = arm_select(" AND s.state = 'active'");
            let closed = arm_select(" AND s.state = 'closed'");
            let unknown = arm_select(" AND s.state = 'unknown'");
            format!(
                "SELECT id, created_at, revision, org_revision, state, status, lifecycle, \
                        lifecycle_phase, harness, model, repository, branch, native_id, recency \
                 FROM ( \
                   SELECT * FROM ({active}) \
                   UNION ALL \
                   SELECT * FROM ({closed}) \
                   UNION ALL \
                   SELECT * FROM ({unknown}) \
                 ) \
                 ORDER BY recency DESC, id DESC LIMIT ?"
            )
        }
    }
}

impl Database {
    pub(super) fn unresolved_lifecycle_candidates(
        &self,
        after: Option<InternalCursor>,
        limit: usize,
    ) -> Result<UnresolvedLifecyclePage> {
        if !(1..=INTERNAL_CHUNK_MAX_ROWS).contains(&limit) {
            return Err(StoreError::Invalid(
                "invalid unresolved lifecycle limit".into(),
            ));
        }
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let scope = read_snapshot_scope(
            &tx,
            &self.workspace,
            &self.history_cursor_instance,
            self.write_sequence,
        )?;
        if let Some(cursor) = &after {
            validate_cursor(cursor, &scope, UNRESOLVED_FILTER_TAG)?;
        }
        let sql = unresolved_lifecycle_sql(after.is_some());
        let arm_limit = i64::try_from(limit + 1)
            .map_err(|_| StoreError::Invalid("invalid unresolved lifecycle limit".into()))?;
        let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(7);
        for _ in 0..2 {
            if let Some(cursor) = &after {
                params.push(cursor.recency.into());
                params.push(cursor.id.clone().into());
            }
            params.push(arm_limit.into());
        }
        params.push(arm_limit.into());

        let mut stmt = tx.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
        let mut candidates = Vec::with_capacity(limit);
        let mut has_more = false;
        let mut row_bytes = 0usize;
        let empty_envelope_size = serde_json::to_vec(&UnresolvedLifecyclePage {
            scope: scope.clone(),
            candidates: Vec::new(),
            cursor: None,
            has_more: false,
        })?
        .len();
        while let Some(row) = rows.next()? {
            if candidates.len() == limit {
                has_more = true;
                break;
            }
            let candidate = parse_unresolved_row(row)?;
            let encoded_len = serde_json::to_vec(&candidate)?.len();
            let with_sep = encoded_len + usize::from(!candidates.is_empty());
            if empty_envelope_size + row_bytes + with_sep > INTERNAL_PAGE_MAX_BYTES {
                if candidates.is_empty() {
                    return Err(StoreError::TooLarge);
                }
                has_more = true;
                break;
            }
            row_bytes += with_sep;
            candidates.push(candidate);
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;

        let cursor = trim_rows_to_page_budget(
            &mut candidates,
            &scope,
            UNRESOLVED_FILTER_TAG,
            has_more,
            |row| (row.recency, row.id.clone()),
            |slice, next_cursor, more| {
                #[derive(Serialize)]
                #[serde(rename_all = "camelCase")]
                struct PageView<'a> {
                    scope: &'a InventorySnapshotScope,
                    candidates: &'a [UnresolvedLifecycleCandidate],
                    cursor: Option<&'a InternalCursor>,
                    has_more: bool,
                }
                Ok(serde_json::to_vec(&PageView {
                    scope: &scope,
                    candidates: slice,
                    cursor: next_cursor,
                    has_more: more,
                })?
                .len())
            },
        )?;

        Ok(UnresolvedLifecyclePage {
            scope,
            candidates,
            cursor,
            has_more,
        })
    }

    pub(super) fn workspace_inventory_counts(&self) -> Result<WorkspaceInventoryCounts> {
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let scope = read_snapshot_scope(
            &tx,
            &self.workspace,
            &self.history_cursor_instance,
            self.write_sequence,
        )?;
        let mut stmt =
            tx.prepare("SELECT state, COUNT(*) FROM sessions WHERE deleted = 0 GROUP BY state")?;
        let mut rows = stmt.query([])?;
        let mut active = 0u64;
        let mut closed = 0u64;
        let mut archived = 0u64;
        let mut unknown = 0u64;
        while let Some(row) = rows.next()? {
            let state: String = row.get(0)?;
            let count_raw: i64 = row.get(1)?;
            let count = u64::try_from(count_raw).map_err(|_| StoreError::Corrupt)?;
            match state.as_str() {
                "active" => active = count,
                "closed" => closed = count,
                "archived" => archived = count,
                "unknown" => unknown = count,
                _ => return Err(StoreError::Corrupt),
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;

        let total = active
            .checked_add(closed)
            .and_then(|sum| sum.checked_add(archived))
            .and_then(|sum| sum.checked_add(unknown))
            .ok_or(StoreError::Corrupt)?;

        Ok(WorkspaceInventoryCounts {
            scope,
            active,
            closed,
            archived,
            unknown,
            total,
        })
    }

    pub(super) fn membership_batch(
        &self,
        ids: &[String],
        expected_scope: Option<&InventorySnapshotScope>,
    ) -> Result<MembershipBatch> {
        if ids.len() > MEMBERSHIP_BATCH_MAX_IDS {
            return Err(StoreError::TooLarge);
        }
        for id in ids {
            if !valid_session_id(id) {
                return Err(StoreError::Invalid("invalid session id".into()));
            }
        }
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let scope = read_snapshot_scope(
            &tx,
            &self.workspace,
            &self.history_cursor_instance,
            self.write_sequence,
        )?;
        if let Some(expected) = expected_scope {
            if expected != &scope {
                return Err(StoreError::Conflict);
            }
        }
        let mut stmt = tx.prepare(
            "SELECT s.deleted, EXISTS(SELECT 1 FROM deletion_jobs j WHERE j.id = s.id) \
             FROM sessions s WHERE s.id = ?1",
        )?;
        let mut existing_ids = Vec::with_capacity(ids.len());
        for id in ids {
            let row: Option<(i64, bool)> = stmt
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            match row {
                Some((0, true)) => return Err(StoreError::Corrupt),
                Some((0, false)) => existing_ids.push(id.clone()),
                Some((1, _)) | None => {}
                Some(_) => return Err(StoreError::Corrupt),
            }
        }
        drop(stmt);
        tx.commit()?;
        Ok(MembershipBatch {
            scope,
            existing_ids,
        })
    }

    pub(super) fn internal_inventory_page(
        &self,
        query: InternalInventoryQuery,
    ) -> Result<InternalInventoryPage> {
        if !(1..=INTERNAL_CHUNK_MAX_ROWS).contains(&query.limit) {
            return Err(StoreError::Invalid(
                "invalid internal inventory limit".into(),
            ));
        }
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let scope = read_snapshot_scope(
            &tx,
            &self.workspace,
            &self.history_cursor_instance,
            self.write_sequence,
        )?;
        let filter_tag = query.filter.tag();
        if let Some(cursor) = &query.cursor {
            validate_cursor(cursor, &scope, filter_tag)?;
        }

        let sql = internal_inventory_sql(query.filter, query.cursor.is_some());
        let arm_limit = i64::try_from(query.limit + 1)
            .map_err(|_| StoreError::Invalid("invalid internal inventory limit".into()))?;
        let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(10);
        match query.filter {
            InternalInventoryFilter::All => {
                if let Some(cursor) = &query.cursor {
                    params.push(cursor.recency.into());
                    params.push(cursor.id.clone().into());
                }
                params.push(arm_limit.into());
            }
            InternalInventoryFilter::State(state) => {
                params.push(state.as_str().to_owned().into());
                if let Some(cursor) = &query.cursor {
                    params.push(cursor.recency.into());
                    params.push(cursor.id.clone().into());
                }
                params.push(arm_limit.into());
            }
            InternalInventoryFilter::Unarchived => {
                for _ in 0..3 {
                    if let Some(cursor) = &query.cursor {
                        params.push(cursor.recency.into());
                        params.push(cursor.id.clone().into());
                    }
                    params.push(arm_limit.into());
                }
                params.push(arm_limit.into());
            }
        }

        let mut stmt = tx.prepare(&sql)?;
        let mut query_rows = stmt.query(rusqlite::params_from_iter(params))?;
        let mut rows = Vec::with_capacity(query.limit);
        let mut has_more = false;
        let mut row_bytes = 0usize;
        let empty_envelope_size = serde_json::to_vec(&InternalInventoryPage {
            scope: scope.clone(),
            rows: Vec::new(),
            cursor: None,
            has_more: false,
        })?
        .len();
        while let Some(row) = query_rows.next()? {
            if rows.len() == query.limit {
                has_more = true;
                break;
            }
            let record = parse_internal_session_row(row)?;
            let encoded_len = serde_json::to_vec(&record)?.len();
            let with_sep = encoded_len + usize::from(!rows.is_empty());
            if empty_envelope_size + row_bytes + with_sep > INTERNAL_PAGE_MAX_BYTES {
                if rows.is_empty() {
                    return Err(StoreError::TooLarge);
                }
                has_more = true;
                break;
            }
            row_bytes += with_sep;
            rows.push(record);
        }
        drop(query_rows);
        drop(stmt);
        tx.commit()?;

        let cursor = trim_rows_to_page_budget(
            &mut rows,
            &scope,
            filter_tag,
            has_more,
            |row| (row.recency, row.id.clone()),
            |slice, next_cursor, more| {
                #[derive(Serialize)]
                #[serde(rename_all = "camelCase")]
                struct PageView<'a> {
                    scope: &'a InventorySnapshotScope,
                    rows: &'a [InternalSessionRecord],
                    cursor: Option<&'a InternalCursor>,
                    has_more: bool,
                }
                Ok(serde_json::to_vec(&PageView {
                    scope: &scope,
                    rows: slice,
                    cursor: next_cursor,
                    has_more: more,
                })?
                .len())
            },
        )?;

        Ok(InternalInventoryPage {
            scope,
            rows,
            cursor,
            has_more,
        })
    }
}

pub(super) async fn collect_retained_membership(
    store: &SessionStore,
    ids: Vec<String>,
) -> Result<RetainedMembership> {
    let mut deduped = BTreeSet::new();
    for id in ids {
        if !valid_session_id(&id) {
            return Err(StoreError::Invalid("invalid session id".into()));
        }
        deduped.insert(id);
        if deduped.len() > RETAINED_MEMBERSHIP_MAX_IDS {
            return Err(StoreError::TooLarge);
        }
    }
    if deduped.is_empty() {
        let batch = store.membership_batch(Vec::new(), None).await?;
        return Ok(RetainedMembership {
            scope: batch.scope,
            existing_ids: HashSet::new(),
            missing_ids: HashSet::new(),
        });
    }

    let ordered: Vec<String> = deduped.into_iter().collect();
    let mut scope: Option<InventorySnapshotScope> = None;
    let mut existing_ids = HashSet::with_capacity(ordered.len());
    let mut missing_ids = HashSet::new();

    for chunk in ordered.chunks(MEMBERSHIP_BATCH_MAX_IDS) {
        let batch = store
            .membership_batch(chunk.to_vec(), scope.clone())
            .await?;
        match &scope {
            None => scope = Some(batch.scope),
            Some(expected) if expected != &batch.scope => return Err(StoreError::Conflict),
            Some(_) => {}
        }
        let found: HashSet<String> = batch.existing_ids.into_iter().collect();
        for id in chunk {
            if found.contains(id) {
                existing_ids.insert(id.clone());
            } else {
                missing_ids.insert(id.clone());
            }
        }
    }

    Ok(RetainedMembership {
        scope: scope.ok_or(StoreError::Unavailable)?,
        existing_ids,
        missing_ids,
    })
}

pub(super) async fn collect_internal_inventory(
    store: &SessionStore,
    filter: InternalInventoryFilter,
    chunk_limit: usize,
    max_rows: usize,
) -> Result<InternalInventorySnapshot> {
    if !(1..=INTERNAL_CHUNK_MAX_ROWS).contains(&chunk_limit)
        || !(1..=INTERNAL_INVENTORY_MAX_ROWS).contains(&max_rows)
    {
        return Err(StoreError::Invalid(
            "invalid internal inventory limit".into(),
        ));
    }

    let mut scope: Option<InventorySnapshotScope> = None;
    let mut cursor: Option<InternalCursor> = None;
    let mut rows = Vec::new();

    loop {
        let remaining = max_rows.saturating_sub(rows.len());
        let page = store
            .internal_inventory_page(InternalInventoryQuery {
                filter,
                limit: chunk_limit.min(remaining.max(1)),
                cursor,
            })
            .await?;
        match &scope {
            None => scope = Some(page.scope),
            Some(expected) if expected != &page.scope => return Err(StoreError::Conflict),
            Some(_) => {}
        }
        if rows.len().saturating_add(page.rows.len()) > max_rows {
            return Err(StoreError::TooLarge);
        }
        rows.extend(page.rows);
        if !page.has_more {
            break;
        }
        if rows.len() >= max_rows {
            return Err(StoreError::TooLarge);
        }
        cursor = Some(page.cursor.ok_or(StoreError::Corrupt)?);
    }

    Ok(InternalInventorySnapshot {
        scope: scope.ok_or(StoreError::Unavailable)?,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{closed_document, document};
    use super::*;
    use crate::harness::{ResumeMemory, ResumeState, ResumeStrategy};

    #[allow(clippy::too_many_arguments)]
    fn session_doc_with(
        id: &str,
        status: &str,
        lifecycle: &str,
        lifecycle_phase: &str,
        last_activity: &str,
        repo: Option<&str>,
        branch: Option<&str>,
        native_id: Option<&str>,
    ) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            format!("Title {id}"),
            "/workspace",
            status,
            "2026-01-01T00:00:00Z",
            last_activity,
        );
        meta.lifecycle = lifecycle.into();
        meta.lifecycle_phase = lifecycle_phase.into();
        meta.repo_root = repo.map(str::to_owned);
        meta.branch = branch.map(str::to_owned);
        if let Some(native) = native_id {
            meta.resume = Some(ResumeMemory {
                state: ResumeState::Available,
                preferred_strategy: ResumeStrategy::Exact,
                harness_session_id: Some(native.into()),
                latest_fallback: false,
                last_seen_at: None,
            });
        }
        serde_json::to_value(meta).unwrap()
    }

    fn seed_closed_history(db: &mut Database, count: usize, start_minute: usize) {
        for idx in 0..count {
            let minute = start_minute + idx;
            let day = 1 + (minute / (24 * 60));
            let hour = (minute / 60) % 24;
            let min = minute % 60;
            let ts = format!("2026-02-{day:02}T{hour:02}:{min:02}:00Z");
            let doc = session_doc_with(
                &format!("closed-{idx:04}"),
                "ended",
                "dead",
                "ended",
                &ts,
                Some("/repo/history"),
                Some("feature/history"),
                Some(&format!("native-closed-{idx:04}")),
            );
            db.insert(doc).unwrap();
        }
    }

    #[test]
    fn unresolved_lifecycle_candidates_finds_orphans_beyond_history_page_and_uses_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();

        // Older unresolved sessions sit behind 120 newer closed/archived rows
        // (well past the 50-row default and 100-row max UI history page).
        db.insert(session_doc_with(
            "orphan-running",
            "running",
            "alive",
            "active",
            "2026-01-02T00:00:00Z",
            Some("/repo/a"),
            Some("main"),
            None,
        ))
        .unwrap();
        db.insert(session_doc_with(
            "orphan-creating",
            "creating",
            "creating",
            "creating",
            "2026-01-03T00:00:00Z",
            Some("/repo/a"),
            Some("feat/new"),
            None,
        ))
        .unwrap();
        db.insert(session_doc_with(
            "orphan-unknown",
            "running",
            "dead",
            "ended",
            "2026-01-04T00:00:00Z",
            None,
            None,
            None,
        ))
        .unwrap();
        db.insert(session_doc_with(
            "deleted-active",
            "running",
            "alive",
            "active",
            "2026-01-05T00:00:00Z",
            None,
            None,
            None,
        ))
        .unwrap();
        db.conn
            .execute(
                "UPDATE sessions SET deleted=1 WHERE id='deleted-active'",
                [],
            )
            .unwrap();

        seed_closed_history(&mut db, 120, 0);
        for idx in 0..20 {
            let id = format!("closed-{idx:04}");
            db.organize(&id, "2026-01-01T00:00:00Z", "0", "archived")
                .unwrap();
        }

        let first = db.unresolved_lifecycle_candidates(None, 2).unwrap();
        assert_eq!(first.candidates.len(), 2);
        assert!(first.has_more);
        let cursor = first.cursor.clone().expect("first page must return cursor");
        let second = db
            .unresolved_lifecycle_candidates(Some(cursor.clone()), 2)
            .unwrap();
        assert_eq!(second.candidates.len(), 1);
        assert!(!second.has_more);
        assert!(second.cursor.is_none());
        assert_eq!(first.scope, second.scope);

        let mut found: Vec<_> = first
            .candidates
            .into_iter()
            .chain(second.candidates)
            .collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<&str> = found.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["orphan-creating", "orphan-running", "orphan-unknown"]
        );
        assert_eq!(found[0].state, "active");
        assert_eq!(found[0].status, "creating");
        assert_eq!(found[0].lifecycle, "creating");
        assert_eq!(found[0].lifecycle_phase, "creating");
        assert_eq!(found[1].state, "active");
        assert_eq!(found[1].status, "running");
        assert_eq!(found[2].state, "unknown");
        assert_eq!(found[2].status, "running");

        // Verify actual query plans use history_state index in every arm and never
        // scan closed/archived history via history_all or a full table scan.
        let explain_plan = |sql: &str, param_count: usize| -> Vec<String> {
            let mut plan_stmt = db
                .conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let params = vec![rusqlite::types::Value::Integer(3); param_count];
            let rows = plan_stmt
                .query_map(rusqlite::params_from_iter(params), |r| {
                    r.get::<_, String>(3)
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            rows
        };
        let unresolved_plan = explain_plan(&unresolved_lifecycle_sql(false), 3);
        assert_eq!(
            unresolved_plan
                .iter()
                .filter(|detail| detail.contains("USING INDEX history_state"))
                .count(),
            2,
            "expected history_state index in both unresolved arms, got: {unresolved_plan:?}"
        );
        assert!(
            unresolved_plan
                .iter()
                .all(|detail| !detail.contains("history_all") && !detail.contains("SCAN sessions")),
            "unresolved query must not scan history_all or sessions table: {unresolved_plan:?}"
        );
        let unarchived_plan = explain_plan(
            &internal_inventory_sql(InternalInventoryFilter::Unarchived, false),
            4,
        );
        assert_eq!(
            unarchived_plan
                .iter()
                .filter(|detail| detail.contains("USING INDEX history_state"))
                .count(),
            3,
            "expected history_state index in all 3 unarchived arms, got: {unarchived_plan:?}"
        );
        assert!(
            unarchived_plan
                .iter()
                .all(|detail| !detail.contains("history_all") && !detail.contains("SCAN sessions")),
            "unarchived query must not scan history_all or sessions table: {unarchived_plan:?}"
        );

        // Verify cursor-continuation query plans (has_cursor = true) keep the same index usage.
        let unresolved_cursor_plan = explain_plan(&unresolved_lifecycle_sql(true), 7);
        assert_eq!(
            unresolved_cursor_plan
                .iter()
                .filter(|detail| detail.contains("USING INDEX history_state"))
                .count(),
            2,
            "expected history_state index in both cursor unresolved arms, got: {unresolved_cursor_plan:?}"
        );
        assert!(
            unresolved_cursor_plan
                .iter()
                .all(|detail| !detail.contains("history_all") && !detail.contains("SCAN sessions")),
            "cursor unresolved query must not scan history_all or sessions: {unresolved_cursor_plan:?}"
        );
        let unarchived_cursor_plan = explain_plan(
            &internal_inventory_sql(InternalInventoryFilter::Unarchived, true),
            10,
        );
        assert_eq!(
            unarchived_cursor_plan
                .iter()
                .filter(|detail| detail.contains("USING INDEX history_state"))
                .count(),
            3,
            "expected history_state index in all 3 cursor unarchived arms, got: {unarchived_cursor_plan:?}"
        );
        assert!(
            unarchived_cursor_plan
                .iter()
                .all(|detail| !detail.contains("history_all") && !detail.contains("SCAN sessions")),
            "cursor unarchived query must not scan history_all or sessions: {unarchived_cursor_plan:?}"
        );
        let all_cursor_plan = explain_plan(
            &internal_inventory_sql(InternalInventoryFilter::All, true),
            3,
        );
        assert!(
            all_cursor_plan
                .iter()
                .any(|detail| detail.contains("USING INDEX history_all")),
            "expected history_all index in All cursor query, got: {all_cursor_plan:?}"
        );
        assert!(
            all_cursor_plan
                .iter()
                .all(|detail| !detail.contains("SCAN sessions")),
            "All cursor query must not full-scan sessions: {all_cursor_plan:?}"
        );

        // Concurrent mutation bumps generation -> stale cursor fails closed.
        db.insert(closed_document("late-session")).unwrap();
        assert!(matches!(
            db.unresolved_lifecycle_candidates(Some(cursor), 2),
            Err(StoreError::Conflict)
        ));

        // Reopen invalidates cursor even without a generation change.
        let fresh = db.unresolved_lifecycle_candidates(None, 2).unwrap();
        let reopen_cursor = fresh.cursor.unwrap();
        drop(db);
        let reopened = Database::open(&path, "/workspace").unwrap();
        assert!(matches!(
            reopened.unresolved_lifecycle_candidates(Some(reopen_cursor), 2),
            Err(StoreError::Conflict)
        ));
    }

    #[test]
    fn workspace_inventory_counts_aggregates_all_states_beyond_ui_page_and_detects_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();

        seed_closed_history(&mut db, 110, 0);
        for idx in 0..45 {
            let id = format!("closed-{idx:04}");
            db.organize(&id, "2026-01-01T00:00:00Z", "0", "archived")
                .unwrap();
        }
        for idx in 0..4 {
            db.insert(document(&format!("active-{idx}"))).unwrap();
        }
        for idx in 0..2 {
            db.insert(session_doc_with(
                &format!("unknown-{idx}"),
                "running",
                "dead",
                "ended",
                "2026-01-01T01:00:00Z",
                None,
                None,
                None,
            ))
            .unwrap();
        }
        for idx in 0..3 {
            let id = format!("deleted-{idx}");
            db.insert(closed_document(&id)).unwrap();
            db.conn
                .execute("UPDATE sessions SET deleted=1 WHERE id=?1", [&id])
                .unwrap();
        }

        let counts = db.workspace_inventory_counts().unwrap();
        assert_eq!(counts.active, 4);
        assert_eq!(counts.closed, 65);
        assert_eq!(counts.archived, 45);
        assert_eq!(counts.unknown, 2);
        assert_eq!(counts.total, 116);

        // Corrupt state value fails closed rather than silently dropping a row.
        db.conn
            .execute("UPDATE sessions SET state='bogus' WHERE id='active-0'", [])
            .unwrap();
        assert!(matches!(
            db.workspace_inventory_counts(),
            Err(StoreError::Corrupt)
        ));
    }

    #[tokio::test]
    async fn retained_membership_spans_batches_beyond_256_and_ui_page_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();

        // Empty query still binds to a valid store scope.
        let empty = store.retained_membership(Vec::new()).await.unwrap();
        assert!(empty.existing_ids.is_empty());
        assert!(empty.missing_ids.is_empty());

        // Seed 120 sessions (> UI page cap).
        for idx in 0..120 {
            let id = format!("sess-{idx:04}");
            store.create(closed_document(&id)).await.unwrap();
        }

        // Build 310 candidate IDs (spanning 2 x 256-ID batches) including duplicates,
        // sessions beyond page 1, and absent IDs.
        let mut requested = Vec::with_capacity(320);
        for idx in 0..120 {
            requested.push(format!("sess-{idx:04}"));
        }
        for idx in 0..190 {
            requested.push(format!("missing-{idx:04}"));
        }
        requested.push("sess-0119".into());
        requested.push("missing-0000".into());

        let membership = store.retained_membership(requested).await.unwrap();
        assert_eq!(membership.existing_ids.len(), 120);
        assert_eq!(membership.missing_ids.len(), 190);
        assert!(membership.existing_ids.contains("sess-0000"));
        assert!(membership.existing_ids.contains("sess-0119"));
        assert!(membership.missing_ids.contains("missing-0189"));
        assert!(membership.existing_ids.is_disjoint(&membership.missing_ids));

        // Invalid session ID fails closed.
        assert!(matches!(
            store.retained_membership(vec!["bad/id".into()]).await,
            Err(StoreError::Invalid(_))
        ));

        // Stale scope between batches fails closed with Conflict.
        let batch1 = store
            .membership_batch(vec!["sess-0000".into()], None)
            .await
            .unwrap();
        store
            .create(closed_document("sess-concurrent"))
            .await
            .unwrap();
        assert!(matches!(
            store
                .membership_batch(vec!["sess-0119".into()], Some(batch1.scope))
                .await,
            Err(StoreError::Conflict)
        ));

        // Corrupt non-deleted row paired with a deletion job fails closed.
        let conn = Connection::open(dir.path().join("session-store/v1.sqlite")).unwrap();
        conn.execute(
            "INSERT INTO deletion_jobs VALUES ('sess-0005','2026-01-01T00:00:00Z',0)",
            [],
        )
        .unwrap();
        assert!(matches!(
            store.retained_membership(vec!["sess-0005".into()]).await,
            Err(StoreError::Corrupt)
        ));

        store.close().await.unwrap();
        assert!(matches!(
            store.retained_membership(vec!["sess-0000".into()]).await,
            Err(StoreError::Unavailable)
        ));
    }

    #[tokio::test]
    async fn internal_inventory_scan_covers_beyond_ui_page_preserves_facts_and_rejects_truncation()
    {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();

        for idx in 0..110 {
            let day = 1 + (idx / 24);
            let hour = idx % 24;
            let ts = format!("2026-03-{day:02}T{hour:02}:00:00Z");
            store
                .create(session_doc_with(
                    &format!("hist-{idx:04}"),
                    "ended",
                    "dead",
                    "ended",
                    &ts,
                    Some("/repo/recorded"),
                    Some(&format!("branch-{idx:04}")),
                    Some(&format!("native-{idx:04}")),
                ))
                .await
                .unwrap();
        }
        for idx in 0..30 {
            store
                .organize(
                    format!("hist-{idx:04}"),
                    "2026-01-01T00:00:00Z".into(),
                    "0".into(),
                    "archived".into(),
                )
                .await
                .unwrap();
        }
        for idx in 0..5 {
            store
                .create(session_doc_with(
                    &format!("live-{idx}"),
                    "running",
                    "alive",
                    "active",
                    &format!("2026-04-01T0{idx}:00:00Z"),
                    Some("/repo/active"),
                    Some("feat/live"),
                    None,
                ))
                .await
                .unwrap();
        }

        // Complete scan across 115 records using 25-row chunks.
        let all = store
            .collect_internal_inventory(InternalInventoryFilter::All, 25, 200)
            .await
            .unwrap();
        assert_eq!(all.rows.len(), 115);
        assert_eq!(all.rows.first().unwrap().id, "live-4");
        assert!(all.rows.first().unwrap().native_id.is_none());
        assert_eq!(all.rows.last().unwrap().id, "hist-0000");
        assert_eq!(
            all.rows.last().unwrap().repository.as_deref(),
            Some("/repo/recorded")
        );
        assert_eq!(
            all.rows.last().unwrap().branch.as_deref(),
            Some("branch-0000")
        );
        assert_eq!(
            all.rows.last().unwrap().native_id.as_deref(),
            Some("native-0000")
        );
        assert_eq!(all.rows.last().unwrap().state, "archived");
        assert_eq!(all.rows.last().unwrap().organization_revision, "1");

        // Unarchived excludes the 30 archived rows.
        let unarchived = store
            .collect_internal_inventory(InternalInventoryFilter::Unarchived, 25, 200)
            .await
            .unwrap();
        assert_eq!(unarchived.rows.len(), 85);
        assert!(unarchived.rows.iter().all(|r| r.state != "archived"));

        // Active filter returns only the 5 active sessions (conflict-check scope).
        let active = store
            .collect_internal_inventory(
                InternalInventoryFilter::State(InternalSessionState::Active),
                25,
                200,
            )
            .await
            .unwrap();
        assert_eq!(active.rows.len(), 5);
        assert!(active.rows.iter().all(|r| r.state == "active"));

        // Truncated max_rows must fail closed with TooLarge rather than silently truncating.
        assert!(matches!(
            store
                .collect_internal_inventory(InternalInventoryFilter::All, 25, 50)
                .await,
            Err(StoreError::TooLarge)
        ));

        // Cross-filter cursor mismatch fails closed with Conflict.
        let first_all = store
            .internal_inventory_page(InternalInventoryQuery {
                filter: InternalInventoryFilter::All,
                limit: 10,
                cursor: None,
            })
            .await
            .unwrap();
        let all_cursor = first_all.cursor.unwrap();
        assert!(matches!(
            store
                .internal_inventory_page(InternalInventoryQuery {
                    filter: InternalInventoryFilter::Unarchived,
                    limit: 10,
                    cursor: Some(all_cursor.clone()),
                })
                .await,
            Err(StoreError::Conflict)
        ));

        // Concurrent mutation invalidates in-flight chunked cursor.
        store.create(closed_document("late-row")).await.unwrap();
        assert!(matches!(
            store
                .internal_inventory_page(InternalInventoryQuery {
                    filter: InternalInventoryFilter::All,
                    limit: 10,
                    cursor: Some(all_cursor),
                })
                .await,
            Err(StoreError::Conflict)
        ));

        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn internal_inventory_surfaces_busy_corrupt_invalid_and_unavailable_honestly() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(closed_document("s1")).await.unwrap();

        assert!(matches!(
            store.unresolved_lifecycle_candidates(None, 0).await,
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store
                .unresolved_lifecycle_candidates(None, INTERNAL_CHUNK_MAX_ROWS + 1)
                .await,
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store
                .internal_inventory_page(InternalInventoryQuery {
                    filter: InternalInventoryFilter::All,
                    limit: 0,
                    cursor: None,
                })
                .await,
            Err(StoreError::Invalid(_))
        ));

        assert!(matches!(
            store
                .collect_internal_inventory(
                    InternalInventoryFilter::All,
                    10,
                    INTERNAL_INVENTORY_MAX_ROWS + 1,
                )
                .await,
            Err(StoreError::Invalid(_))
        ));

        let other = Connection::open(dir.path().join("session-store/v1.sqlite")).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert!(matches!(
            store.workspace_inventory_counts().await,
            Err(StoreError::Busy)
        ));
        assert!(matches!(
            store.unresolved_lifecycle_candidates(None, 10).await,
            Err(StoreError::Busy)
        ));
        other.execute_batch("ROLLBACK").unwrap();

        other
            .execute("UPDATE store_header SET epoch='not-a-uuid'", [])
            .unwrap();
        assert!(matches!(
            store.workspace_inventory_counts().await,
            Err(StoreError::Corrupt)
        ));

        store.close().await.unwrap();
        assert!(matches!(
            store.workspace_inventory_counts().await,
            Err(StoreError::Unavailable)
        ));
    }

    #[test]
    fn internal_inventory_page_trims_to_byte_budget_and_continues_via_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let long_repo = format!("/{}", "r".repeat(60_000));
        let long_branch = "b".repeat(40_000);
        for idx in 0..5 {
            db.insert(session_doc_with(
                &format!("wide-{idx}"),
                "ended",
                "dead",
                "ended",
                &format!("2026-05-01T0{idx}:00:00Z"),
                Some(&long_repo),
                Some(&long_branch),
                None,
            ))
            .unwrap();
        }

        // Request all 5 rows (~500 KiB total), which exceeds the 256 KiB page budget.
        let mut collected = Vec::new();
        let mut cursor = None;
        let mut pages = 0usize;
        loop {
            let page = db
                .internal_inventory_page(InternalInventoryQuery {
                    filter: InternalInventoryFilter::All,
                    limit: 5,
                    cursor,
                })
                .unwrap();
            let encoded_len = serde_json::to_vec(&page).unwrap().len();
            assert!(
                encoded_len <= INTERNAL_PAGE_MAX_BYTES,
                "page exceeded byte budget: {encoded_len}"
            );
            assert!(!page.rows.is_empty());
            pages += 1;
            collected.extend(page.rows.into_iter().map(|r| r.id));
            if !page.has_more {
                break;
            }
            cursor = page.cursor;
        }
        assert!(
            pages >= 2,
            "expected byte budget to split into multiple pages"
        );
        assert_eq!(
            collected,
            vec!["wide-4", "wide-3", "wide-2", "wide-1", "wide-0"]
        );
    }

    #[test]
    fn active_only_mutation_invalidates_internal_cursor_without_bumping_history_generation() {
        use crate::metadata::internal_mutations::{InternalMutation, PeonPolicy};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();

        db.insert(session_doc_with(
            "active-a",
            "running",
            "alive",
            "active",
            "2026-01-02T00:00:00Z",
            Some("/repo/a"),
            Some("main"),
            None,
        ))
        .unwrap();
        db.insert(session_doc_with(
            "active-b",
            "running",
            "alive",
            "active",
            "2026-01-03T00:00:00Z",
            Some("/repo/a"),
            Some("main"),
            None,
        ))
        .unwrap();
        db.insert(session_doc_with(
            "active-c",
            "running",
            "alive",
            "active",
            "2026-01-04T00:00:00Z",
            Some("/repo/a"),
            Some("main"),
            None,
        ))
        .unwrap();

        let unresolved_p1 = db.unresolved_lifecycle_candidates(None, 1).unwrap();
        assert_eq!(unresolved_p1.candidates[0].id, "active-c");
        let unresolved_cursor = unresolved_p1.cursor.unwrap();

        let scan_p1 = db
            .internal_inventory_page(InternalInventoryQuery {
                filter: InternalInventoryFilter::State(InternalSessionState::Active),
                limit: 1,
                cursor: None,
            })
            .unwrap();
        let scan_cursor = scan_p1.cursor.unwrap();
        let gen_before = unresolved_p1.scope.generation();

        // Advance active-a's recency via an active-only internal mutation (which
        // intentionally leaves store_header.generation unchanged for UI history).
        let inference: crate::peon::PeonInference = serde_json::from_value(serde_json::json!({
            "observedStatus": "working",
            "phase": "coding",
            "summary": "active progress",
            "nextAction": null,
            "needsUserInput": false,
            "detectedQuestion": null,
            "suggestedOptions": null,
            "blockerDescription": null,
            "failedCommand": null,
            "failedTest": null,
            "capacityHints": null,
            "confidence": 0.9
        }))
        .unwrap();
        db.mutate_internal(
            "active-a",
            "2026-01-01T00:00:00Z",
            None,
            &InternalMutation::Peon {
                inference,
                timestamp: "2026-06-01T00:00:00Z".into(),
                provider: None,
                history_summary: None,
                policy: PeonPolicy::Infer,
            },
        )
        .unwrap();

        let fresh_counts = db.workspace_inventory_counts().unwrap();
        assert_eq!(
            fresh_counts.scope.generation(),
            gen_before,
            "active-only mutation must preserve history generation"
        );
        assert!(
            matches!(
                db.unresolved_lifecycle_candidates(Some(unresolved_cursor), 1),
                Err(StoreError::Conflict)
            ),
            "active-only recency mutation must invalidate unresolved cursor"
        );
        assert!(
            matches!(
                db.internal_inventory_page(InternalInventoryQuery {
                    filter: InternalInventoryFilter::State(InternalSessionState::Active),
                    limit: 1,
                    cursor: Some(scan_cursor),
                }),
                Err(StoreError::Conflict)
            ),
            "active-only recency mutation must invalidate internal inventory cursor"
        );

        // Out-of-band external SQLite write must also invalidate via PRAGMA data_version.
        let fresh_p1 = db.unresolved_lifecycle_candidates(None, 1).unwrap();
        assert_eq!(fresh_p1.candidates[0].id, "active-a");
        let ext_cursor = fresh_p1.cursor.unwrap();
        let external = Connection::open(&path).unwrap();
        external
            .execute(
                "UPDATE sessions SET recency = recency + 1 WHERE id = 'active-b'",
                [],
            )
            .unwrap();
        assert!(
            matches!(
                db.unresolved_lifecycle_candidates(Some(ext_cursor), 1),
                Err(StoreError::Conflict)
            ),
            "cross-connection SQLite write must invalidate cursor via PRAGMA data_version"
        );
    }
}
