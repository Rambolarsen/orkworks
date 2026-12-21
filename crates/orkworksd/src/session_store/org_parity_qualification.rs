//! Private offline schema-3 bounded historical reads, search, cross-state Favorites paging,
//! explicit ReadBudget enforcement, query-plan checks, and 724 / 10k / 100k synthetic scale
//! qualification (ADR 0103 / ADR 0124 / #1244 Slice 3C).
//!
//! Strictly offline/private qualification. No production consumers, live cutover, or
//! runtime route selection belong here.

use super::org_parity::{
    choice_str, decode_raw_organization_row, project_effective_organization_on_conn,
    EffectiveOrganizationView, RawOrgRow, SchemaV3ParityStore,
};
use super::{
    bump_generation, live_response_byte_bound, queries, read_document, recorded_state, Result,
    StoreError, HISTORY_CURSOR_MAX_BYTES, HISTORY_PAGE_MAX_BYTES, LIVE_RESPONSE_MAX_BYTES,
    MAX_RECORD, SESSION_SUMMARY_MAX_BYTES,
};
use crate::metadata::session_transactions::{MetadataRevision, RevisionedSession};
use crate::session_archive::{
    is_valid_session_id, ManagedHookFileRecord, ManagedWorktreeCleanupStatus,
    ManagedWorktreeProjection, SessionState,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rusqlite::TransactionBehavior;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};

pub(crate) const HISTORY_PAGE_WARM_BUDGET_MS: u64 = 100;
pub(crate) const SEARCH_WARM_BUDGET_MS: u64 = 250;
pub(crate) const LIVE_READ_WARM_BUDGET_MS: u64 = 50;

const SUMMARY_SELECT_V3: &str = "SELECT s.id, s.created_at, s.revision, s.state, s.favorited, s.recency,
 substr(s.title, 1, 192), substr(s.summary, 1, 320), substr(s.repository, 1, 128),
 substr(s.branch, 1, 64), substr(s.harness, 1, 64), substr(s.model, 1, 64), substr(s.native_id, 1, 128),
 (length(CAST(coalesce(s.title, '') AS BLOB)) > length(CAST(coalesce(substr(s.title, 1, 192), '') AS BLOB))
  OR length(CAST(coalesce(s.summary, '') AS BLOB)) > length(CAST(coalesce(substr(s.summary, 1, 320), '') AS BLOB))
  OR length(CAST(coalesce(s.repository, '') AS BLOB)) > length(CAST(coalesce(substr(s.repository, 1, 128), '') AS BLOB))
  OR length(CAST(coalesce(s.branch, '') AS BLOB)) > length(CAST(coalesce(substr(s.branch, 1, 64), '') AS BLOB))
  OR length(CAST(coalesce(s.harness, '') AS BLOB)) > length(CAST(coalesce(substr(s.harness, 1, 64), '') AS BLOB))
  OR length(CAST(coalesce(s.model, '') AS BLOB)) > length(CAST(coalesce(substr(s.model, 1, 64), '') AS BLOB))
  OR length(CAST(coalesce(s.native_id, '') AS BLOB)) > length(CAST(coalesce(substr(s.native_id, 1, 128), '') AS BLOB))),
 o.id, o.created_at, o.choice, o.revision, o.changed_at, o.favorited, o.archived_at, o.restored_at, o.managed_worktree
 FROM sessions s LEFT JOIN organization o ON o.id = s.id";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct SchemaV3HistoryQuery {
    pub(crate) state: Option<String>,
    pub(crate) favorited_only: bool,
    pub(crate) harness: Option<String>,
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) text: String,
    pub(crate) limit: Option<usize>,
    pub(crate) cursor: Option<SchemaV3HistoryCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SchemaV3HistoryCursor {
    epoch: String,
    #[serde(default)]
    instance: String,
    workspace: String,
    generation: i64,
    digest: String,
    recency: i64,
    id: String,
}

impl SchemaV3HistoryCursor {
    pub(crate) fn from_token(token: &str) -> Result<Self> {
        if token.is_empty() || token.len() > HISTORY_CURSOR_MAX_BYTES {
            return Err(StoreError::Invalid("invalid history cursor".into()));
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| StoreError::Invalid("invalid history cursor".into()))?;
        let cursor: Self = serde_json::from_slice(&bytes)?;
        if cursor.epoch.is_empty()
            || cursor.instance.is_empty()
            || cursor.workspace.is_empty()
            || cursor.digest.is_empty()
            || cursor.generation < 0
            || !is_valid_session_id(&cursor.id)
        {
            return Err(StoreError::Invalid("invalid history cursor".into()));
        }
        Ok(cursor)
    }

    pub(crate) fn token(&self) -> Result<String> {
        let token = URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?);
        if token.len() > HISTORY_CURSOR_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        Ok(token)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SchemaV3Summary {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) revision: String,
    pub(crate) organization_revision: String,
    pub(crate) state: String,
    pub(crate) favorited: bool,
    pub(crate) recency: i64,
    pub(crate) title: String,
    pub(crate) summary: Option<String>,
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) native_id: Option<String>,
    pub(crate) preview_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) managed_worktree: Option<ManagedWorktreeProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SchemaV3HistoryPage {
    pub(crate) rows: Vec<SchemaV3Summary>,
    pub(crate) cursor: Option<SchemaV3HistoryCursor>,
    pub(crate) has_more: bool,
    pub(crate) generation: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EncodedHistoryPage<'a> {
    rows: &'a [SchemaV3Summary],
    cursor: Option<String>,
    has_more: bool,
    generation: String,
}

impl SchemaV3HistoryPage {
    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let bytes = self.encode_rows(&self.rows)?;
        if bytes.len() > HISTORY_PAGE_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        Ok(bytes)
    }

    fn envelope_size(&self) -> Result<usize> {
        Ok(self.encode_rows(&[])?.len())
    }

    fn encode_rows(&self, rows: &[SchemaV3Summary]) -> Result<Vec<u8>> {
        let cursor = self
            .cursor
            .as_ref()
            .map(SchemaV3HistoryCursor::token)
            .transpose()?;
        Ok(serde_json::to_vec(&EncodedHistoryPage {
            rows,
            cursor,
            has_more: self.has_more,
            generation: self.generation.to_string(),
        })?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SchemaV3LiveRows {
    pub(crate) rows: Vec<SchemaV3Summary>,
    pub(crate) history_generation: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SchemaV3OffPageDetail {
    pub(crate) document: serde_json::Value,
    pub(crate) organization: EffectiveOrganizationView,
    pub(crate) history_generation: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticScaleConfig {
    pub(crate) history_count: usize,
    pub(crate) live_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticScaleFixture {
    pub(crate) history_count: usize,
    pub(crate) live_ids: Vec<String>,
    pub(crate) off_page_deep_id: String,
    pub(crate) selective_query: String,
    pub(crate) broad_query: String,
    pub(crate) expected_selective_matches: usize,
    pub(crate) expected_favorited_count: usize,
    pub(crate) expected_archived_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QualificationRunConfig {
    pub(crate) reads_per_workload: usize,
    pub(crate) runs: usize,
}

pub(crate) const MAX_RECORDED_WORKLOAD_FAILURES: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkloadFailureSample {
    pub(crate) run: usize,
    pub(crate) iteration: usize,
    pub(crate) elapsed_ms: f64,
    pub(crate) error: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkloadMetrics {
    pub(crate) name: String,
    pub(crate) iterations: usize,
    pub(crate) run_p95_ms: Vec<f64>,
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) p99_ms: f64,
    pub(crate) max_ms: f64,
    pub(crate) max_encoded_bytes: usize,
    pub(crate) max_bytes_bound: usize,
    pub(crate) failures: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) failure_samples: Vec<WorkloadFailureSample>,
    pub(crate) budget_ms: u64,
    pub(crate) within_budget: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScaleQualificationReport {
    pub(crate) history_count: usize,
    pub(crate) live_count: usize,
    pub(crate) sqlite_version: String,
    pub(crate) os: String,
    pub(crate) arch: String,
    pub(crate) runs: usize,
    pub(crate) reads_per_workload: usize,
    pub(crate) workloads: Vec<WorkloadMetrics>,
    pub(crate) all_within_budget: bool,
}

type RawSummaryRow = (
    String,
    String,
    String,
    String,
    i64,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    Option<String>,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn extract_raw_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawSummaryRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
        row.get(16)?,
        row.get(17)?,
        row.get(18)?,
        row.get(19)?,
        row.get(20)?,
        row.get(21)?,
        row.get(22)?,
    ))
}

fn truncate_chars(value: String, max_chars: usize) -> (String, bool) {
    let mut chars = value.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    let was_truncated = chars.next().is_some();
    (truncated, was_truncated)
}

// Bound list-summary managed-worktree strings so even worst-case \u00XX-escaped
// display fields (960 chars * 6 bytes) plus a near-4 KiB OrganizationRecord remain
// strictly within SESSION_SUMMARY_MAX_BYTES (8 KiB). Full untruncated projection
// remains available via `read_off_page_detail`.
fn bound_worktree_projection_for_summary(
    wt: ManagedWorktreeProjection,
) -> (ManagedWorktreeProjection, bool) {
    let (root, t_root) = truncate_chars(wt.root, 80);
    let (branch, t_branch) = truncate_chars(wt.branch, 48);
    let (base_ref, t_base) = truncate_chars(wt.base_ref, 32);
    let (cleanup_note, t_cleanup) = match wt.cleanup_note {
        Some(note) => {
            let (s, t) = truncate_chars(note, 32);
            (Some(s), t)
        }
        None => (None, false),
    };
    let t_hook = wt.hook_note.is_some();
    let any_truncated = t_root || t_branch || t_base || t_cleanup || t_hook;
    (
        ManagedWorktreeProjection {
            root,
            branch,
            base_ref,
            cleanup_status: wt.cleanup_status,
            cleanup_note,
            hook_note: None,
        },
        any_truncated,
    )
}

fn decode_summary_v3_raw(raw_row: RawSummaryRow) -> Result<SchemaV3Summary> {
    let (
        id,
        created_at,
        revision,
        state,
        indexed_favorited,
        recency,
        title,
        summary,
        repository,
        branch,
        harness,
        model,
        native_id,
        mut preview_truncated,
        org_id,
        o_created_at,
        o_choice,
        o_revision,
        o_changed_at,
        o_favorited,
        o_archived_at,
        o_restored_at,
        o_managed_worktree,
    ) = raw_row;

    if !is_valid_session_id(&id)
        || created_at.is_empty()
        || !matches!(state.as_str(), "active" | "closed" | "archived" | "unknown")
    {
        return Err(StoreError::Corrupt);
    }
    MetadataRevision::try_from(revision.clone()).map_err(|_| StoreError::Corrupt)?;

    let (organization_revision, favorited, managed_worktree) = match org_id {
        None => {
            if indexed_favorited != 0 || state == "archived" {
                return Err(StoreError::Corrupt);
            }
            ("0".to_owned(), false, None)
        }
        Some(_) => {
            let raw: RawOrgRow = (
                o_created_at.ok_or(StoreError::Corrupt)?,
                o_choice.ok_or(StoreError::Corrupt)?,
                o_revision.ok_or(StoreError::Corrupt)?,
                o_changed_at.ok_or(StoreError::Corrupt)?,
                o_favorited.ok_or(StoreError::Corrupt)?,
                o_archived_at,
                o_restored_at,
                o_managed_worktree,
            );
            let record = decode_raw_organization_row(&id, &created_at, raw)?;
            if indexed_favorited != i64::from(record.favorited) {
                return Err(StoreError::Corrupt);
            }
            let archived_state = state == "archived";
            if archived_state != (record.state == SessionState::Archived) {
                return Err(StoreError::Corrupt);
            }
            let bounded_wt = record.managed_worktree.map(|wt| {
                let (proj, truncated) =
                    bound_worktree_projection_for_summary(ManagedWorktreeProjection::from(wt));
                preview_truncated |= truncated;
                proj
            });
            (record.revision.to_string(), record.favorited, bounded_wt)
        }
    };

    Ok(SchemaV3Summary {
        id,
        created_at,
        revision,
        organization_revision,
        state,
        favorited,
        recency,
        title,
        summary,
        repository,
        branch,
        harness,
        model,
        native_id,
        preview_truncated,
        managed_worktree,
    })
}

fn validate_history_query(query: &SchemaV3HistoryQuery) -> Result<usize> {
    let limit = query.limit.unwrap_or(50);
    if !(1..=100).contains(&limit)
        || query
            .state
            .as_deref()
            .is_some_and(|s| !matches!(s, "closed" | "archived" | "all"))
    {
        return Err(StoreError::Invalid("invalid history query".into()));
    }
    for value in [&query.harness, &query.repository, &query.branch]
        .into_iter()
        .flatten()
    {
        if value.len() > 4096 {
            return Err(StoreError::TooLarge);
        }
    }
    Ok(limit)
}

fn build_history_sql(
    query: &SchemaV3HistoryQuery,
    search: Option<String>,
    cursor: Option<&SchemaV3HistoryCursor>,
    fetch_limit: usize,
) -> (String, Vec<rusqlite::types::Value>) {
    let mut sql = format!("{SUMMARY_SELECT_V3} WHERE s.deleted = 0");
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if query.favorited_only {
        sql.push_str(" AND s.favorited = 1");
        if let Some(state @ ("closed" | "archived")) = query.state.as_deref() {
            // Unary '+' keeps SQLite walking `history_favorites` in pre-sorted recency order.
            sql.push_str(" AND +s.state = ?");
            values.push(state.to_owned().into());
        }
    } else {
        match query.state.as_deref().unwrap_or("all") {
            state @ ("closed" | "archived") => {
                sql.push_str(" AND s.state = ?");
                values.push(state.to_owned().into());
            }
            _ => {
                // Unary '+' prevents SQLite from choosing `history_state` + temp B-tree sort
                // for `IN (...)`, steering it onto `history_all(deleted, recency DESC, id DESC)`.
                sql.push_str(" AND +s.state IN ('closed', 'unknown')");
            }
        }
    }
    for (column, value) in [
        ("harness", &query.harness),
        ("repository", &query.repository),
        ("branch", &query.branch),
    ] {
        if let Some(value) = value {
            sql.push_str(&format!(" AND s.{column} = ?"));
            values.push(value.clone().into());
        }
    }
    if let Some(search) = search {
        sql.push_str(
            " AND s.search_rowid IN (SELECT rowid FROM metadata_search WHERE metadata_search MATCH ?)",
        );
        values.push(search.into());
    }
    if let Some(c) = cursor {
        sql.push_str(" AND (s.recency, s.id) < (?, ?)");
        values.push(c.recency.into());
        values.push(c.id.clone().into());
    }
    sql.push_str(" ORDER BY s.recency DESC, s.id DESC LIMIT ?");
    values.push((fetch_limit as i64).into());
    (sql, values)
}

fn history_read_budget(query: &SchemaV3HistoryQuery) -> Duration {
    if query.text.trim().is_empty() {
        Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS)
    } else {
        Duration::from_millis(SEARCH_WARM_BUDGET_MS)
    }
}

pub(crate) fn query_history_page(
    store: &SchemaV3ParityStore,
    query: SchemaV3HistoryQuery,
) -> Result<SchemaV3HistoryPage> {
    let budget = history_read_budget(&query);
    query_history_page_with_clock(store, query, budget, Instant::now)
}

pub(crate) fn query_history_page_with_clock<F>(
    store: &SchemaV3ParityStore,
    query: SchemaV3HistoryQuery,
    deadline: Duration,
    now: F,
) -> Result<SchemaV3HistoryPage>
where
    F: FnMut() -> Instant + Send + 'static,
{
    let limit = validate_history_query(&query)?;
    let _budget = queries::ReadBudget::with_deadline_and_clock(store.conn(), deadline, now);
    let search = queries::tokens(store.conn(), &query.text)?;
    let digest = hex::encode(Sha256::digest(serde_json::to_vec(&(
        &query.state,
        query.favorited_only,
        &query.harness,
        &query.repository,
        &query.branch,
        &query.text,
    ))?));
    let tx = store.conn().unchecked_transaction()?;
    let (epoch, workspace, generation): (String, String, i64) = tx.query_row(
        "SELECT epoch, workspace, generation FROM store_header WHERE singleton = 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let workspace_hash = hex::encode(Sha256::digest(workspace.as_bytes()));
    if let Some(c) = &query.cursor {
        if !is_valid_session_id(&c.id) {
            return Err(StoreError::Invalid("invalid history cursor".into()));
        }
        let cursor_token_ok = c
            .token()
            .is_ok_and(|tok| tok.len() <= HISTORY_CURSOR_MAX_BYTES);
        if !cursor_token_ok
            || c.epoch != epoch
            || c.instance != store.history_cursor_instance()
            || c.workspace != workspace_hash
            || c.generation != generation
            || c.digest != digest
        {
            return Err(StoreError::Conflict);
        }
    }

    let (sql, values) = build_history_sql(&query, search, query.cursor.as_ref(), limit + 1);
    let mut statement = tx.prepare(&sql)?;
    let raw_rows: Vec<RawSummaryRow> = statement
        .query_map(rusqlite::params_from_iter(values), extract_raw_summary_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    tx.commit()?;
    drop(_budget);

    let mut page = SchemaV3HistoryPage {
        rows: Vec::with_capacity(raw_rows.len().min(limit)),
        cursor: None,
        has_more: false,
        generation,
    };
    let mut row_bytes = 0usize;
    let mut row_sizes = Vec::with_capacity(raw_rows.len().min(limit));
    let empty_page_size = page.envelope_size()?;

    for raw_row in raw_rows {
        if page.rows.len() == limit {
            page.has_more = true;
            break;
        }
        let summary = decode_summary_v3_raw(raw_row)?;
        let size = serde_json::to_vec(&summary)?.len();
        if size > SESSION_SUMMARY_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        let size_with_separator = size + usize::from(!page.rows.is_empty());
        if empty_page_size + row_bytes + size_with_separator > HISTORY_PAGE_MAX_BYTES {
            page.has_more = true;
            break;
        }
        row_bytes += size_with_separator;
        row_sizes.push(size_with_separator);
        page.rows.push(summary);
    }

    if page.has_more {
        loop {
            let last = page.rows.last().ok_or(StoreError::TooLarge)?;
            page.cursor = Some(SchemaV3HistoryCursor {
                epoch: epoch.clone(),
                instance: store.history_cursor_instance().to_owned(),
                workspace: workspace_hash.clone(),
                generation,
                digest: digest.clone(),
                recency: last.recency,
                id: last.id.clone(),
            });
            if row_bytes + page.envelope_size()? <= HISTORY_PAGE_MAX_BYTES {
                break;
            }
            row_bytes -= row_sizes.pop().ok_or(StoreError::TooLarge)?;
            page.rows.truncate(row_sizes.len());
        }
    }
    Ok(page)
}

pub(crate) fn read_live_summaries(
    store: &SchemaV3ParityStore,
    ids: &[String],
) -> Result<SchemaV3LiveRows> {
    // Use the standard 100 ms SQLite hard-interruption ceiling for live PK lookups
    // (preserving headroom over the 50 ms warm p95 qualification budget).
    read_live_summaries_with_clock(
        store,
        ids,
        Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS),
        Instant::now,
    )
}

pub(crate) fn read_live_summaries_with_clock<F>(
    store: &SchemaV3ParityStore,
    ids: &[String],
    deadline: Duration,
    now: F,
) -> Result<SchemaV3LiveRows>
where
    F: FnMut() -> Instant + Send + 'static,
{
    if live_response_byte_bound(ids.len()) > LIVE_RESPONSE_MAX_BYTES {
        return Err(StoreError::TooLarge);
    }
    let _budget = queries::ReadBudget::with_deadline_and_clock(store.conn(), deadline, now);
    let tx = store.conn().unchecked_transaction()?;
    let history_generation: i64 = tx.query_row(
        "SELECT generation FROM store_header WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    let mut statement = tx.prepare(&format!(
        "{SUMMARY_SELECT_V3} WHERE s.deleted = 0 AND s.id = ?1"
    ))?;
    let mut raw_rows = Vec::with_capacity(ids.len());
    for id in ids {
        let mut iter = statement.query([id])?;
        let Some(row) = iter.next()? else {
            return Err(StoreError::Missing);
        };
        raw_rows.push(extract_raw_summary_row(row)?);
    }
    drop(statement);
    tx.commit()?;
    drop(_budget);

    let mut rows = Vec::with_capacity(raw_rows.len());
    for raw_row in raw_rows {
        let summary = decode_summary_v3_raw(raw_row)?;
        if serde_json::to_vec(&summary)?.len() > SESSION_SUMMARY_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        rows.push(summary);
    }
    Ok(SchemaV3LiveRows {
        rows,
        history_generation,
    })
}

pub(crate) fn read_off_page_detail(
    store: &SchemaV3ParityStore,
    id: &str,
    runtime_active: bool,
) -> Result<Option<SchemaV3OffPageDetail>> {
    read_off_page_detail_with_clock(
        store,
        id,
        runtime_active,
        Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS),
        Instant::now,
    )
}

pub(crate) fn read_off_page_detail_with_clock<F>(
    store: &SchemaV3ParityStore,
    id: &str,
    runtime_active: bool,
    deadline: Duration,
    now: F,
) -> Result<Option<SchemaV3OffPageDetail>>
where
    F: FnMut() -> Instant + Send + 'static,
{
    if !is_valid_session_id(id) {
        return Err(StoreError::Invalid("invalid session identity".into()));
    }
    let _budget = queries::ReadBudget::with_deadline_and_clock(store.conn(), deadline, now);
    let tx = store.conn().unchecked_transaction()?;
    let history_generation: i64 = tx.query_row(
        "SELECT generation FROM store_header WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    let Some(document) = read_document(&tx, id, false)? else {
        tx.commit()?;
        return Ok(None);
    };
    let parsed: RevisionedSession =
        serde_json::from_value(document.clone()).map_err(|_| StoreError::Corrupt)?;
    let recorded_lifecycle = recorded_state(&parsed.metadata);
    let organization = project_effective_organization_on_conn(
        &tx,
        id,
        &parsed.metadata.created_at,
        recorded_lifecycle,
        runtime_active,
    )?;
    tx.commit()?;

    Ok(Some(SchemaV3OffPageDetail {
        document,
        organization,
        history_generation,
    }))
}

pub(crate) fn explain_history_query_plan(
    store: &SchemaV3ParityStore,
    query: &SchemaV3HistoryQuery,
) -> Result<Vec<String>> {
    let limit = validate_history_query(query)?;
    let search = queries::tokens(store.conn(), &query.text)?;
    let (sql, values) = build_history_sql(query, search, query.cursor.as_ref(), limit + 1);
    let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
    let mut stmt = store.conn().prepare(&explain_sql)?;
    let details = stmt
        .query_map(rusqlite::params_from_iter(values), |r| {
            r.get::<_, String>(3)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(details)
}

pub(crate) fn explain_live_lookup_plan(store: &SchemaV3ParityStore) -> Result<Vec<String>> {
    let explain_sql =
        format!("EXPLAIN QUERY PLAN {SUMMARY_SELECT_V3} WHERE s.deleted = 0 AND s.id = ?1");
    let mut stmt = store.conn().prepare(&explain_sql)?;
    let details = stmt
        .query_map(["live-0"], |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(details)
}

pub(crate) fn populate_synthetic_scale_store(
    path: &Path,
    workspace: &str,
    config: &SyntheticScaleConfig,
) -> Result<SyntheticScaleFixture> {
    if config.history_count == 0 || config.live_count == 0 {
        return Err(StoreError::Invalid(
            "scale config requires non-zero history_count and live_count".into(),
        ));
    }
    let mut store = SchemaV3ParityStore::create(path, workspace)?;
    let base_time = DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
        .map_err(|_| StoreError::Corrupt)?
        .with_timezone(&Utc);
    let selective_query = "needle_rare_0042".to_owned();
    let broad_query = "common_workspace_task".to_owned();

    let mut live_ids = Vec::with_capacity(config.live_count);
    let mut expected_selective_matches = 0usize;
    let mut expected_favorited_count = 0usize;
    let mut expected_archived_count = 0usize;

    let tx = store
        .conn_mut()
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut insert_session = tx.prepare(
            "INSERT INTO sessions(
                id, created_at, revision, search_rowid, retention_at, metadata,
                state, harness, model, repository, branch, native_id, outcome,
                recency, title, summary, favorited, deleted
             ) VALUES (?1, ?2, '1', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0)",
        )?;
        let mut insert_fts = tx.prepare(
            "INSERT INTO metadata_search(rowid, id, title, summary, repository, branch, native_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        let mut insert_org = tx.prepare(
            "INSERT INTO organization(
                id, created_at, choice, revision, changed_at, favorited, archived_at, restored_at, managed_worktree
             ) VALUES (?1, ?2, ?3, '1', ?4, ?5, ?6, NULL, ?7)",
        )?;

        let mut search_rowid = 0i64;
        let harnesses = ["codex", "claude", "opencode"];
        let repos = ["/work/orkworks", "/work/core-lib", "/work/web-docs"];

        // 1. Insert historical sessions (0..history_count).
        for i in 0..config.history_count {
            search_rowid += 1;
            let id = format!("hist-{i:06}");
            // Deliberate recency ties in buckets of 16 to exercise (recency DESC, id DESC) paging.
            let ts = base_time + ChronoDuration::seconds(((i / 16) * 30) as i64);
            let ts_iso = ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let recency_micros = ts.timestamp_micros();
            let harness = harnesses[i % harnesses.len()];
            let repo = repos[i % repos.len()];
            let branch = format!("feat/slice-{}", i % 64);
            let model = if harness == "codex" {
                "gpt-5.4"
            } else {
                "claude-sonnet-4-6"
            };
            let native_id = format!("native-{i:06}");

            let is_archived = i % 100 >= 70 && i % 100 < 98;
            let is_unknown = i % 100 >= 98;
            let is_favorited = i % 20 == 0;
            let has_worktree = i % 13 == 0;
            let is_selective = i == 0 || (i % 1000 == 42);
            let is_broad = i % 5 < 2; // 40% match rate

            if is_archived {
                expected_archived_count += 1;
            }
            if is_favorited {
                expected_favorited_count += 1;
            }
            if is_selective && !is_archived {
                expected_selective_matches += 1;
            }

            let state = if is_archived {
                "archived"
            } else if is_unknown {
                "unknown"
            } else {
                "closed"
            };
            let (status, lifecycle, lifecycle_phase, outcome) = if is_unknown {
                ("running", "unknown", "unknown", None)
            } else {
                ("ended", "dead", "ended", Some("completed"))
            };

            let title = match (is_selective, is_broad) {
                (true, true) => format!("Session {i:06} {selective_query} {broad_query}"),
                (true, false) => format!("Session {i:06} {selective_query} targeted fix"),
                (false, true) => format!("Session {i:06} {broad_query} workflow"),
                (false, false) => format!("Session {i:06} routine implementation"),
            };
            let summary = format!(
                "Synthetic historical summary for {id} on {branch} using {harness}/{model} with realistic metadata payload"
            );

            let doc = serde_json::json!({
                "id": id,
                "label": title,
                "workspace": workspace,
                "task": format!("Synthetic task {i:06}"),
                "harnessId": harness,
                "modelId": model,
                "cwd": repo,
                "status": status,
                "workPhase": if is_unknown { "running" } else { "idle" },
                "lifecyclePhase": lifecycle_phase,
                "lifecycle": lifecycle,
                "connectivity": "online",
                "terminalOutcome": outcome,
                "observedStatus": null,
                "summary": summary,
                "nextAction": null,
                "needsUserInput": null,
                "detectedQuestion": null,
                "suggestedOptions": null,
                "blockerDescription": null,
                "failedCommand": null,
                "failedTest": null,
                "capacityHints": null,
                "peonLastInference": null,
                "createdAt": ts_iso,
                "lastActivity": ts_iso,
                "lastOutputAt": ts_iso,
                "metadataSource": "synthetic",
                "metadataConfidence": 1.0,
                "repoRoot": repo,
                "branch": branch,
                "dirty": false,
                "changedFiles": 0,
                "isWorktree": has_worktree,
                "metadataRevision": "1"
            });
            let doc_json = serde_json::to_string(&doc)?;
            if i == 0 {
                let _: crate::metadata::session_transactions::RevisionedSession =
                    serde_json::from_str(&doc_json)?;
            }

            insert_session.execute(rusqlite::params![
                id,
                ts_iso,
                search_rowid,
                recency_micros,
                doc_json,
                state,
                harness,
                model,
                repo,
                branch,
                native_id,
                outcome,
                recency_micros,
                title,
                summary,
                i64::from(is_favorited),
            ])?;
            insert_fts.execute(rusqlite::params![
                search_rowid,
                id,
                title,
                summary,
                repo,
                branch,
                native_id,
            ])?;

            if is_archived || is_favorited || has_worktree {
                let org_state = if is_archived {
                    SessionState::Archived
                } else {
                    SessionState::Closed
                };
                let archived_at = if is_archived {
                    Some(ts_iso.as_str())
                } else {
                    None
                };
                let worktree_json = if has_worktree {
                    let cleanup_status = match i % 4 {
                        0 => ManagedWorktreeCleanupStatus::Removed,
                        1 => ManagedWorktreeCleanupStatus::Active,
                        2 => ManagedWorktreeCleanupStatus::RetainedDirty,
                        _ => ManagedWorktreeCleanupStatus::RemovalFailed,
                    };
                    let wt = crate::session_archive::ManagedWorktreeRecord {
                        root: format!("/work/trees/{id}"),
                        common_dir: "/work/repo/.git".into(),
                        branch: branch.clone(),
                        base_ref: "main".into(),
                        cleanup_status,
                        cleanup_note: Some("synthetic cleanup state".into()),
                        hook_note: Some("installed".into()),
                        managed_hook_files: vec![ManagedHookFileRecord {
                            relative_path: ".claude/settings.local.json".into(),
                            sha256: "deadbeef".into(),
                        }],
                    };
                    Some(serde_json::to_string(&wt)?)
                } else {
                    None
                };
                insert_org.execute(rusqlite::params![
                    id,
                    ts_iso,
                    choice_str(org_state)?,
                    ts_iso,
                    i64::from(is_favorited),
                    archived_at,
                    worktree_json,
                ])?;
            }
        }

        // 2. Insert `live_count` active sessions (newest recency).
        let live_base = base_time + ChronoDuration::days(365);
        for i in 0..config.live_count {
            search_rowid += 1;
            let id = format!("live-{i:02}");
            let ts = live_base + ChronoDuration::seconds((i * 10) as i64);
            let ts_iso = ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let recency_micros = ts.timestamp_micros();
            let title = format!("Live session {i}");
            let summary = format!("Active live session {i} running in workspace");
            let is_favorited = i == 0;
            if is_favorited {
                expected_favorited_count += 1;
            }
            let doc = serde_json::json!({
                "id": id,
                "label": title,
                "workspace": workspace,
                "task": format!("Live task {i}"),
                "harnessId": "codex",
                "modelId": "gpt-5.4",
                "cwd": "/work/orkworks",
                "status": "running",
                "workPhase": "running",
                "lifecyclePhase": "active",
                "lifecycle": "alive",
                "connectivity": "online",
                "observedStatus": null,
                "summary": summary,
                "nextAction": null,
                "needsUserInput": null,
                "detectedQuestion": null,
                "suggestedOptions": null,
                "blockerDescription": null,
                "failedCommand": null,
                "failedTest": null,
                "capacityHints": null,
                "peonLastInference": null,
                "createdAt": ts_iso,
                "lastActivity": ts_iso,
                "lastOutputAt": ts_iso,
                "metadataSource": "synthetic",
                "metadataConfidence": 1.0,
                "repoRoot": "/work/orkworks",
                "branch": "main",
                "dirty": false,
                "changedFiles": 0,
                "isWorktree": false,
                "metadataRevision": "1"
            });
            let doc_json = serde_json::to_string(&doc)?;
            if i == 0 {
                let _: crate::metadata::session_transactions::RevisionedSession =
                    serde_json::from_str(&doc_json)?;
            }

            insert_session.execute(rusqlite::params![
                id,
                ts_iso,
                search_rowid,
                recency_micros,
                doc_json,
                "active",
                "codex",
                "gpt-5.4",
                "/work/orkworks",
                "main",
                "",
                Option::<&str>::None,
                recency_micros,
                title,
                summary,
                i64::from(is_favorited),
            ])?;
            insert_fts.execute(rusqlite::params![
                search_rowid,
                id,
                title,
                summary,
                "/work/orkworks",
                "main",
                "",
            ])?;
            if is_favorited {
                insert_org.execute(rusqlite::params![
                    id,
                    ts_iso,
                    "closed",
                    ts_iso,
                    1i64,
                    Option::<&str>::None,
                    Option::<&str>::None,
                ])?;
            }
            live_ids.push(id);
        }
    }
    bump_generation(&tx)?;
    tx.commit()?;

    Ok(SyntheticScaleFixture {
        history_count: config.history_count,
        live_ids,
        off_page_deep_id: "hist-000000".to_owned(),
        selective_query,
        broad_query,
        expected_selective_matches,
        expected_favorited_count,
        expected_archived_count,
    })
}

fn percentile_ms(sorted_ms: &[f64], p: f64) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let idx = (((sorted_ms.len() as f64) * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted_ms.len() - 1);
    sorted_ms[idx]
}

fn measure_workload<F>(
    name: &str,
    runs: usize,
    reads_per_run: usize,
    budget_ms: u64,
    max_bytes_bound: usize,
    mut op: F,
) -> WorkloadMetrics
where
    F: FnMut(usize) -> Result<usize>,
{
    let total_iterations = runs * reads_per_run;
    let mut all_samples_ms = Vec::with_capacity(total_iterations);
    let mut run_p95_ms = Vec::with_capacity(runs);
    let mut max_encoded_bytes = 0usize;
    let mut failures = 0usize;
    let mut failure_samples = Vec::new();

    for run_idx in 0..runs {
        let mut run_samples = Vec::with_capacity(reads_per_run);
        for iter_idx in 0..reads_per_run {
            let start = Instant::now();
            match op(run_idx * reads_per_run + iter_idx) {
                Ok(bytes) => {
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    run_samples.push(ms);
                    all_samples_ms.push(ms);
                    max_encoded_bytes = max_encoded_bytes.max(bytes);
                }
                Err(error) => {
                    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                    failures += 1;
                    if failure_samples.len() < MAX_RECORDED_WORKLOAD_FAILURES {
                        failure_samples.push(WorkloadFailureSample {
                            run: run_idx,
                            iteration: iter_idx,
                            elapsed_ms,
                            error: format!("{error:?}"),
                        });
                    }
                }
            }
        }
        run_samples.sort_by(|a, b| a.total_cmp(b));
        run_p95_ms.push(percentile_ms(&run_samples, 0.95));
    }

    all_samples_ms.sort_by(|a, b| a.total_cmp(b));
    let p50_ms = percentile_ms(&all_samples_ms, 0.50);
    // Report worst-run p95 so a single slow run cannot be masked by two fast runs.
    let p95_ms = run_p95_ms.iter().copied().fold(0.0_f64, f64::max);
    let p99_ms = percentile_ms(&all_samples_ms, 0.99);
    let max_ms = all_samples_ms.last().copied().unwrap_or(0.0);
    let every_run_within_budget = run_p95_ms.iter().all(|&p95| p95 <= budget_ms as f64);
    let within_budget =
        failures == 0 && max_encoded_bytes <= max_bytes_bound && every_run_within_budget;

    WorkloadMetrics {
        name: name.to_owned(),
        iterations: total_iterations,
        run_p95_ms,
        p50_ms,
        p95_ms,
        p99_ms,
        max_ms,
        max_encoded_bytes,
        max_bytes_bound,
        failures,
        failure_samples,
        budget_ms,
        within_budget,
    }
}

pub(crate) fn run_scale_qualification_tier(
    path: &Path,
    workspace: &str,
    fixture: &SyntheticScaleFixture,
    config: &QualificationRunConfig,
) -> Result<ScaleQualificationReport> {
    run_scale_qualification_tier_with_read_budget_clock(path, workspace, fixture, config, || {
        Instant::now
    })
}

pub(super) fn run_scale_qualification_tier_with_read_budget_clock<C, F>(
    path: &Path,
    workspace: &str,
    fixture: &SyntheticScaleFixture,
    config: &QualificationRunConfig,
    make_clock: C,
) -> Result<ScaleQualificationReport>
where
    C: Fn() -> F,
    F: FnMut() -> Instant + Send + 'static,
{
    if config.reads_per_workload == 0 || config.runs == 0 {
        return Err(StoreError::Invalid(
            "qualification run config requires non-zero reads_per_workload and runs".into(),
        ));
    }
    let store = SchemaV3ParityStore::open(path, workspace)?;
    let sqlite_version: String = store
        .conn()
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))?;
    let query_page = |query: SchemaV3HistoryQuery| {
        let budget = history_read_budget(&query);
        query_history_page_with_clock(&store, query, budget, make_clock())
    };
    let read_live = || {
        read_live_summaries_with_clock(
            &store,
            &fixture.live_ids,
            Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS),
            make_clock(),
        )
    };
    let read_detail = || {
        read_off_page_detail_with_clock(
            &store,
            &fixture.off_page_deep_id,
            false,
            Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS),
            make_clock(),
        )
    };

    // Warm-up pass (kept outside measured intervals).
    let _ = read_live()?;
    let _ = query_page(SchemaV3HistoryQuery::default())?;
    let _ = query_page(SchemaV3HistoryQuery {
        favorited_only: true,
        ..Default::default()
    })?;
    let _ = query_page(SchemaV3HistoryQuery {
        text: fixture.selective_query.clone(),
        ..Default::default()
    })?;
    let _ = query_page(SchemaV3HistoryQuery {
        text: fixture.broad_query.clone(),
        ..Default::default()
    })?;
    let _ = read_detail()?;

    let mut workloads = Vec::with_capacity(8);

    // 1. Live-5 summaries read (proportional to 5 live sessions, zero history enumeration).
    workloads.push(measure_workload(
        "live_5_read",
        config.runs,
        config.reads_per_workload,
        LIVE_READ_WARM_BUDGET_MS,
        LIVE_RESPONSE_MAX_BYTES,
        |_| {
            let live = read_live()?;
            if live.rows.len() != fixture.live_ids.len() {
                return Err(StoreError::Corrupt);
            }
            Ok(serde_json::to_vec(&live.rows)?.len())
        },
    ));

    // 2. Default history page (50 rows, alternating first page and second page via cursor).
    let first_page_cursor = query_page(SchemaV3HistoryQuery::default())?.cursor;
    workloads.push(measure_workload(
        "history_page_default_50",
        config.runs,
        config.reads_per_workload,
        HISTORY_PAGE_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |i| {
            let cursor = if i % 2 == 1 {
                first_page_cursor.clone()
            } else {
                None
            };
            let page = query_page(SchemaV3HistoryQuery {
                limit: Some(50),
                cursor,
                ..Default::default()
            })?;
            Ok(page.encode()?.len())
        },
    ));

    // 3. Max-limit history page (100 rows, <= 256 KiB).
    workloads.push(measure_workload(
        "history_page_max_100",
        config.runs,
        config.reads_per_workload,
        HISTORY_PAGE_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |_| {
            let page = query_page(SchemaV3HistoryQuery {
                limit: Some(100),
                ..Default::default()
            })?;
            Ok(page.encode()?.len())
        },
    ));

    // 4. Archived history page (50 rows).
    workloads.push(measure_workload(
        "history_page_archived_50",
        config.runs,
        config.reads_per_workload,
        HISTORY_PAGE_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |_| {
            let page = query_page(SchemaV3HistoryQuery {
                state: Some("archived".into()),
                limit: Some(50),
                ..Default::default()
            })?;
            Ok(page.encode()?.len())
        },
    ));

    // 5. Cross-state Favorites page (50 rows).
    workloads.push(measure_workload(
        "favorites_cross_state_50",
        config.runs,
        config.reads_per_workload,
        HISTORY_PAGE_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |_| {
            let page = query_page(SchemaV3HistoryQuery {
                favorited_only: true,
                limit: Some(50),
                ..Default::default()
            })?;
            Ok(page.encode()?.len())
        },
    ));

    // 6. Selective FTS5 search (50 rows).
    workloads.push(measure_workload(
        "search_selective_50",
        config.runs,
        config.reads_per_workload,
        SEARCH_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |_| {
            let page = query_page(SchemaV3HistoryQuery {
                text: fixture.selective_query.clone(),
                limit: Some(50),
                ..Default::default()
            })?;
            if page.rows.is_empty() && fixture.expected_selective_matches > 0 {
                return Err(StoreError::Corrupt);
            }
            Ok(page.encode()?.len())
        },
    ));

    // 7. Broad FTS5 search (~40% match rate, 50 rows).
    workloads.push(measure_workload(
        "search_broad_50",
        config.runs,
        config.reads_per_workload,
        SEARCH_WARM_BUDGET_MS,
        HISTORY_PAGE_MAX_BYTES,
        |_| {
            let page = query_page(SchemaV3HistoryQuery {
                text: fixture.broad_query.clone(),
                limit: Some(50),
                ..Default::default()
            })?;
            if page.rows.is_empty() {
                return Err(StoreError::Corrupt);
            }
            Ok(page.encode()?.len())
        },
    ));

    // 8. Off-page deep detail lookup (oldest row by PK).
    workloads.push(measure_workload(
        "off_page_detail_deep",
        config.runs,
        config.reads_per_workload,
        HISTORY_PAGE_WARM_BUDGET_MS,
        MAX_RECORD,
        |_| {
            let detail = read_detail()?.ok_or(StoreError::Missing)?;
            Ok(serde_json::to_vec(&detail.document)?.len())
        },
    ));

    let all_within_budget = workloads.iter().all(|w| w.within_budget);
    Ok(ScaleQualificationReport {
        history_count: fixture.history_count,
        live_count: fixture.live_ids.len(),
        sqlite_version,
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        runs: config.runs,
        reads_per_workload: config.reads_per_workload,
        workloads,
        all_within_budget,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_archive::{ManagedHookFileRecord, ManagedWorktreeRecord};
    use crate::session_store::org_parity::{OrganizationMutation, OrganizationMutationIntent};
    use rusqlite::Connection;
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    };

    const WORKSPACE: &str = "/workspace/org-parity-qualification";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const ACTIVITY: &str = "2026-01-02T00:00:00Z";
    const NOW_ISO: &str = "2026-03-01T00:00:00Z";

    fn session_doc(
        id: &str,
        status: &str,
        title: &str,
        summary: Option<&str>,
        last_activity: &str,
        harness: &str,
    ) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            title,
            WORKSPACE,
            status,
            CREATED,
            last_activity,
        );
        meta.harness = harness.into();
        meta.summary = summary.map(ToOwned::to_owned);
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
            common_dir: "/secret/common-dir/.git".into(),
            branch: format!("feat/{id}"),
            base_ref: "main".into(),
            cleanup_status: status,
            cleanup_note: Some("dirty files kept".into()),
            hook_note: Some("secret-hook-note".into()),
            managed_hook_files: vec![ManagedHookFileRecord {
                relative_path: ".claude/settings.local.json".into(),
                sha256: "deadbeef".into(),
            }],
        }
    }

    #[test]
    fn history_paging_handles_ties_byte_caps_cursors_churn_reopen_and_cross_state_favorites() {
        let dir = tempfile::tempdir().unwrap();
        let long_workspace = format!("/{}", "workspace".repeat(350));
        let db_path = dir.path().join("paging.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, &long_workspace).unwrap();

        // Insert 5 sessions sharing identical recency (ties) plus an active favorite and an archived favorite with worktree.
        for i in 0..5 {
            let mut doc = session_doc(
                &format!("tie-{i:02}"),
                "ended",
                &format!("Tie session {i}"),
                Some(&"summary-token ".repeat(20)),
                ACTIVITY,
                "codex",
            );
            doc["workspace"] = serde_json::json!(long_workspace);
            store.insert_session(doc).unwrap();
        }
        let mut active_fav = session_doc(
            "active-fav",
            "running",
            "Active favorite session",
            Some("live work"),
            "2026-01-03T00:00:00Z",
            "claude",
        );
        active_fav["workspace"] = serde_json::json!(long_workspace);
        store.insert_session(active_fav).unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "active-fav".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: NOW_ISO.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();

        let mut archived_fav = session_doc(
            "archived-fav",
            "ended",
            "Archived favorite session",
            Some("archived work"),
            "2026-01-04T00:00:00Z",
            "codex",
        );
        archived_fav["workspace"] = serde_json::json!(long_workspace);
        store.insert_session(archived_fav).unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "archived-fav".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: NOW_ISO.into(),
                intent: OrganizationMutationIntent::AttachManagedWorktree {
                    worktree: sample_worktree(
                        "archived-fav",
                        ManagedWorktreeCleanupStatus::RetainedDirty,
                    ),
                },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "archived-fav".into(),
                created_at: CREATED.into(),
                expected_revision: 1,
                now: NOW_ISO.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "archived-fav".into(),
                created_at: CREATED.into(),
                expected_revision: 2,
                now: NOW_ISO.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();

        // Invalid limits and states fail explicitly.
        assert!(matches!(
            query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    limit: Some(0),
                    ..Default::default()
                }
            ),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    limit: Some(101),
                    ..Default::default()
                }
            ),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    state: Some("active".into()),
                    ..Default::default()
                }
            ),
            Err(StoreError::Invalid(_))
        ));

        // Walk default ("all") non-archived history page-by-page (limit=2): excludes active & archived, preserves tie order.
        let mut seen = Vec::new();
        let mut cursor = None;
        let mut first_cursor_token = None;
        loop {
            let page = query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    limit: Some(2),
                    cursor,
                    ..Default::default()
                },
            )
            .unwrap();
            let encoded = page.encode().unwrap();
            assert!(encoded.len() <= HISTORY_PAGE_MAX_BYTES);
            if first_cursor_token.is_none() {
                first_cursor_token = page.cursor.as_ref().map(|c| c.token().unwrap());
            }
            for row in &page.rows {
                seen.push(row.id.clone());
            }
            if !page.has_more {
                assert!(page.cursor.is_none());
                break;
            }
            let tok = page.cursor.as_ref().unwrap().token().unwrap();
            assert!(tok.len() <= HISTORY_CURSOR_MAX_BYTES);
            cursor = Some(SchemaV3HistoryCursor::from_token(&tok).unwrap());
        }
        assert_eq!(seen, vec!["tie-04", "tie-03", "tie-02", "tie-01", "tie-00"]);

        // Malformed / oversize cursors rejected.
        assert!(matches!(
            SchemaV3HistoryCursor::from_token("!!!not-base64!!!"),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            SchemaV3HistoryCursor::from_token(&"a".repeat(HISTORY_CURSOR_MAX_BYTES + 1)),
            Err(StoreError::Invalid(_))
        ));

        // Query-parameter mismatch with cursor -> Conflict.
        let saved_cursor =
            SchemaV3HistoryCursor::from_token(first_cursor_token.as_deref().unwrap()).unwrap();
        assert!(matches!(
            query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    state: Some("archived".into()),
                    cursor: Some(saved_cursor.clone()),
                    ..Default::default()
                }
            ),
            Err(StoreError::Conflict)
        ));

        // Cross-state Favorites query returns both Archived and Active favorites and strips custody fields.
        let fav_page = query_history_page(
            &store,
            SchemaV3HistoryQuery {
                favorited_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            fav_page
                .rows
                .iter()
                .map(|r| (r.id.as_str(), r.state.as_str(), r.favorited))
                .collect::<Vec<_>>(),
            vec![
                ("archived-fav", "archived", true),
                ("active-fav", "active", true),
            ]
        );
        let fav_json = String::from_utf8(fav_page.encode().unwrap()).unwrap();
        assert!(fav_json.contains("feat/archived-fav"));
        assert!(!fav_json.contains("common-dir"));
        assert!(!fav_json.contains("commonDir"));
        assert!(!fav_json.contains("managedHookFiles"));
        assert!(!fav_json.contains("deadbeef"));

        // History churn bumps generation -> prior cursor rejected with Conflict.
        let mut extra = session_doc("churn-1", "ended", "Churn", None, ACTIVITY, "codex");
        extra["workspace"] = serde_json::json!(long_workspace);
        store.insert_session(extra).unwrap();
        assert!(matches!(
            query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    limit: Some(2),
                    cursor: Some(saved_cursor.clone()),
                    ..Default::default()
                }
            ),
            Err(StoreError::Conflict)
        ));

        // Cursor expires on reopen even when epoch and generation are unchanged.
        let fresh_page = query_history_page(
            &store,
            SchemaV3HistoryQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        let before_reopen_cursor = fresh_page.cursor.unwrap();
        drop(store);
        let reopened = SchemaV3ParityStore::open(&db_path, &long_workspace).unwrap();
        assert!(matches!(
            query_history_page(
                &reopened,
                SchemaV3HistoryQuery {
                    limit: Some(2),
                    cursor: Some(before_reopen_cursor),
                    ..Default::default()
                }
            ),
            Err(StoreError::Conflict)
        ));

        // Byte-cap trimming: 80 rows with worst-case escaped display fields PLUS a near-4-KiB
        // ManagedWorktreeRecord stay strictly <= SESSION_SUMMARY_MAX_BYTES per row and <= 256 KiB
        // per page, and make full paging progress with zero skips or duplicates.
        let cap_path = dir.path().join("bytecap.sqlite");
        let mut cap_store = SchemaV3ParityStore::create(&cap_path, WORKSPACE).unwrap();
        let wide_title = "\u{0007}".repeat(192);
        let wide_summary = "\u{0007}".repeat(320);
        let long_root = format!("/work/trees/{}", "r".repeat(1200));
        let long_cleanup_note = "c".repeat(1200);
        let long_hook_note = "h".repeat(800);
        for i in 0..80 {
            let id = format!("wide-{i:03}");
            let mut doc = session_doc(
                &id,
                "ended",
                &wide_title,
                Some(&wide_summary),
                ACTIVITY,
                "codex",
            );
            doc["repoRoot"] = serde_json::json!("\u{0007}".repeat(128));
            doc["branch"] = serde_json::json!("\u{0007}".repeat(64));
            doc["modelId"] = serde_json::json!("\u{0007}".repeat(64));
            cap_store.insert_session(doc).unwrap();
            if i == 79 {
                cap_store
                    .apply_organization_mutation(OrganizationMutation {
                        id: id.clone(),
                        created_at: CREATED.into(),
                        expected_revision: 0,
                        now: NOW_ISO.into(),
                        intent: OrganizationMutationIntent::AttachManagedWorktree {
                            worktree: ManagedWorktreeRecord {
                                root: long_root.clone(),
                                common_dir: "/secret/common-dir/.git".into(),
                                branch: format!("feat/{}", "b".repeat(100)),
                                base_ref: "main".into(),
                                cleanup_status: ManagedWorktreeCleanupStatus::RetainedDirty,
                                cleanup_note: Some(long_cleanup_note.clone()),
                                hook_note: Some(long_hook_note.clone()),
                                managed_hook_files: vec![ManagedHookFileRecord {
                                    relative_path: ".claude/settings.local.json".into(),
                                    sha256: "deadbeef".into(),
                                }],
                            },
                        },
                    })
                    .unwrap();
            }
        }
        let mut walked_ids = Vec::new();
        let mut cap_cursor = None;
        let mut pages_walked = 0usize;
        loop {
            let capped = query_history_page(
                &cap_store,
                SchemaV3HistoryQuery {
                    limit: Some(100),
                    cursor: cap_cursor,
                    ..Default::default()
                },
            )
            .unwrap();
            pages_walked += 1;
            let encoded = capped.encode().unwrap();
            assert!(encoded.len() <= HISTORY_PAGE_MAX_BYTES);
            for row in &capped.rows {
                assert!(serde_json::to_vec(row).unwrap().len() <= SESSION_SUMMARY_MAX_BYTES);
                if row.id == "wide-079" {
                    assert!(row.preview_truncated);
                    let wt = row.managed_worktree.as_ref().unwrap();
                    assert!(wt.root.chars().count() <= 80);
                    assert_eq!(wt.hook_note, None);
                }
                walked_ids.push(row.id.clone());
            }
            if !capped.has_more {
                assert!(capped.cursor.is_none());
                break;
            }
            assert!(capped.cursor.is_some());
            cap_cursor = capped.cursor;
        }
        assert!(
            pages_walked >= 2,
            "byte cap must split 80 worst-case rows across multiple pages"
        );
        let expected_wide: Vec<String> = (0..80).rev().map(|i| format!("wide-{i:03}")).collect();
        assert_eq!(walked_ids, expected_wide);

        // Full untruncated ManagedWorktreeProjection remains intact on off-page detail reads.
        let full_detail = read_off_page_detail(&cap_store, "wide-079", false)
            .unwrap()
            .unwrap();
        let detail_wt = full_detail
            .organization
            .managed_worktree_projection
            .unwrap();
        assert_eq!(detail_wt.root, long_root);
        assert_eq!(
            detail_wt.cleanup_note.as_deref(),
            Some(long_cleanup_note.as_str())
        );
        assert_eq!(
            detail_wt.hook_note.as_deref(),
            Some(long_hook_note.as_str())
        );

        // Tampered sessions.favorited drift, bogus sessions.state, and archived state without
        // archived org row all fail closed with Corrupt.
        drop(cap_store);
        {
            let conn = Connection::open(&cap_path).unwrap();
            conn.execute("UPDATE sessions SET favorited=1 WHERE id='wide-000'", [])
                .unwrap();
            conn.execute("UPDATE sessions SET state='bogus' WHERE id='wide-001'", [])
                .unwrap();
            conn.execute(
                "UPDATE sessions SET state='archived' WHERE id='wide-002'",
                [],
            )
            .unwrap();
        }
        let tampered = SchemaV3ParityStore::open(&cap_path, WORKSPACE).unwrap();
        assert!(matches!(
            query_history_page(
                &tampered,
                SchemaV3HistoryQuery {
                    favorited_only: true,
                    ..Default::default()
                }
            ),
            Err(StoreError::Corrupt)
        ));
        assert!(matches!(
            read_live_summaries(&tampered, &["wide-001".to_owned()]),
            Err(StoreError::Corrupt)
        ));
        assert!(matches!(
            query_history_page(
                &tampered,
                SchemaV3HistoryQuery {
                    state: Some("archived".into()),
                    ..Default::default()
                }
            ),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn fts5_search_handles_selective_broad_invalid_syntax_and_explicit_read_budget_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("search.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        for i in 0..30 {
            let title = if i % 10 == 0 {
                format!("Selective needle_alpha_{i} common_topic")
            } else {
                format!("Routine session {i} common_topic")
            };
            store
                .insert_session(session_doc(
                    &format!("sess-{i:03}"),
                    "ended",
                    &title,
                    Some("shared searchable summary"),
                    &format!("2026-01-02T00:{:02}:00Z", i % 60),
                    "codex",
                ))
                .unwrap();
        }

        // Selective search matches exact subset.
        let selective = query_history_page(
            &store,
            SchemaV3HistoryQuery {
                text: "needle_alpha".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(selective.rows.len(), 3);
        assert!(!selective.has_more);

        // Broad search paginates cleanly across all 30 matches.
        let mut broad_ids = Vec::new();
        let mut cursor = None;
        loop {
            let page = query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    text: "common_topic".into(),
                    limit: Some(10),
                    cursor,
                    ..Default::default()
                },
            )
            .unwrap();
            broad_ids.extend(page.rows.iter().map(|r| r.id.clone()));
            if !page.has_more {
                break;
            }
            cursor = page.cursor;
        }
        assert_eq!(broad_ids.len(), 30);

        // Invalid FTS5 syntax rejected explicitly.
        for bad in [
            "foo OR bar",
            "-excluded",
            "title:secret",
            "a*b",
            "one two three four five six seven eight nine",
        ] {
            assert!(
                matches!(
                    query_history_page(
                        &store,
                        SchemaV3HistoryQuery {
                            text: bad.into(),
                            ..Default::default()
                        }
                    ),
                    Err(StoreError::Invalid(_))
                ),
                "expected Invalid for search text: {bad}"
            );
        }

        // Deterministic ReadBudget expiration via injectable clock returns StoreError::Expired
        // (never an empty Ok page) and clears the progress handler afterward.
        let base = Instant::now();
        let ticks = Arc::new(AtomicU64::new(0));
        let ticks_clone = Arc::clone(&ticks);
        let expired = query_history_page_with_clock(
            &store,
            SchemaV3HistoryQuery {
                text: "common_topic".into(),
                ..Default::default()
            },
            Duration::from_millis(10),
            move || {
                let n = ticks_clone.fetch_add(1, Ordering::Relaxed);
                base + Duration::from_millis(n * 50)
            },
        );
        assert!(matches!(expired, Err(StoreError::Expired)));

        // Subsequent normal query succeeds because ReadBudget cleared the progress handler on drop.
        let recovered = query_history_page(
            &store,
            SchemaV3HistoryQuery {
                text: "needle_alpha".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(recovered.rows.len(), 3);
    }

    #[test]
    fn live_summaries_and_off_page_detail_avoid_history_enumeration_and_preserve_recorded_facts() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("live-detail.sqlite");
        let mut store = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();

        for i in 0..5 {
            store
                .insert_session(session_doc(
                    &format!("live-{i}"),
                    "running",
                    &format!("Live session {i}"),
                    None,
                    "2026-02-01T00:00:00Z",
                    "codex",
                ))
                .unwrap();
        }
        store
            .insert_session(session_doc(
                "deep-archived",
                "ended",
                "Deep historical session",
                Some("recorded summary"),
                "2025-01-01T00:00:00Z",
                "claude",
            ))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "deep-archived".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: NOW_ISO.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();

        let live_ids: Vec<String> = (0..5).map(|i| format!("live-{i}")).collect();
        let live = read_live_summaries(&store, &live_ids).unwrap();
        assert_eq!(live.rows.len(), 5);
        assert!(live.history_generation > 0);
        assert_eq!(
            live.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["live-0", "live-1", "live-2", "live-3", "live-4"]
        );

        // Missing ID -> StoreError::Missing.
        assert!(matches!(
            read_live_summaries(&store, &["missing-id".to_owned()]),
            Err(StoreError::Missing)
        ));

        // Off-page exact detail read works by PK without scanning history.
        let detail = read_off_page_detail(&store, "deep-archived", false)
            .unwrap()
            .expect("deep-archived must exist");
        assert_eq!(detail.document["id"], "deep-archived");
        assert_eq!(detail.organization.effective_state, SessionState::Archived);
        assert_eq!(
            detail.organization.effective_archived_at.as_deref(),
            Some(NOW_ISO)
        );
        // Active runtime overrides effective state while preserving stored archived_at.
        let active_override = read_off_page_detail(&store, "deep-archived", true)
            .unwrap()
            .unwrap();
        assert_eq!(
            active_override.organization.effective_state,
            SessionState::Active
        );
        assert_eq!(active_override.organization.effective_archived_at, None);
        assert_eq!(
            active_override.organization.stored_archived_at.as_deref(),
            Some(NOW_ISO)
        );
        assert!(read_off_page_detail(&store, "does-not-exist", false)
            .unwrap()
            .is_none());
    }

    #[test]
    fn query_plans_use_targeted_indexes_without_full_table_scans_or_history_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("plans.sqlite");
        let _fixture = populate_synthetic_scale_store(
            &db_path,
            WORKSPACE,
            &SyntheticScaleConfig {
                history_count: 200,
                live_count: 5,
            },
        )
        .unwrap();
        let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();

        let live_plan = explain_live_lookup_plan(&store).unwrap().join("\n");
        assert!(
            !live_plan.contains("SCAN s"),
            "live lookup must not full-scan sessions: {live_plan}"
        );

        let first_page_cursor = query_history_page(&store, SchemaV3HistoryQuery::default())
            .unwrap()
            .cursor
            .unwrap();

        for (label, query, expected_index) in [
            (
                "default all history",
                SchemaV3HistoryQuery::default(),
                "history_all",
            ),
            (
                "cursor paginated history",
                SchemaV3HistoryQuery {
                    cursor: Some(first_page_cursor),
                    ..Default::default()
                },
                "history_all",
            ),
            (
                "closed history",
                SchemaV3HistoryQuery {
                    state: Some("closed".into()),
                    ..Default::default()
                },
                "history_state",
            ),
            (
                "archived history",
                SchemaV3HistoryQuery {
                    state: Some("archived".into()),
                    ..Default::default()
                },
                "history_state",
            ),
            (
                "cross-state favorites",
                SchemaV3HistoryQuery {
                    favorited_only: true,
                    ..Default::default()
                },
                "history_favorites",
            ),
            (
                "closed favorites",
                SchemaV3HistoryQuery {
                    state: Some("closed".into()),
                    favorited_only: true,
                    ..Default::default()
                },
                "history_favorites",
            ),
            (
                "archived favorites",
                SchemaV3HistoryQuery {
                    state: Some("archived".into()),
                    favorited_only: true,
                    ..Default::default()
                },
                "history_favorites",
            ),
            (
                "harness filtered",
                SchemaV3HistoryQuery {
                    state: Some("closed".into()),
                    harness: Some("codex".into()),
                    ..Default::default()
                },
                "history_harness",
            ),
        ] {
            let plan = explain_history_query_plan(&store, &query)
                .unwrap()
                .join("\n");
            assert!(
                plan.contains(expected_index),
                "{label} plan must use {expected_index}: {plan}"
            );
            assert!(
                !plan.contains("USE TEMP B-TREE FOR ORDER BY"),
                "{label} plan must avoid temp B-tree sort: {plan}"
            );
            assert!(
                !plan.contains("SCAN s "),
                "{label} plan must not full-scan sessions: {plan}"
            );
        }

        for (label, text) in [
            ("selective search", "needle_rare_00"),
            ("broad search", "common_workspace_task"),
        ] {
            let search_plan = explain_history_query_plan(
                &store,
                &SchemaV3HistoryQuery {
                    text: text.into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .join("\n");
            assert!(
                search_plan.contains("metadata_search"),
                "{label} plan must use FTS5 metadata_search: {search_plan}"
            );
            assert!(
                !search_plan.contains("SCAN s "),
                "{label} plan must not full-scan sessions: {search_plan}"
            );
        }
    }

    #[test]
    fn offline_scale_qualification_passes_accepted_budgets_at_724_and_10k_records() {
        let dir = tempfile::tempdir().unwrap();
        for history_count in [724usize, 10_000usize] {
            let db_path = dir.path().join(format!("scale-{history_count}.sqlite"));
            let fixture = populate_synthetic_scale_store(
                &db_path,
                WORKSPACE,
                &SyntheticScaleConfig {
                    history_count,
                    live_count: 5,
                },
            )
            .unwrap();
            let run_config = QualificationRunConfig {
                reads_per_workload: 25,
                runs: 2,
            };
            // In optimized builds, enforce both real wall-clock ReadBudget deadlines and
            // warm p95 budgets. In unoptimized debug builds, decouple SQLite's ReadBudget
            // clock from OS thread descheduling (matching queries::tests) so parallel
            // `cargo test` contention cannot cause spurious StoreError::Expired aborts while
            // still validating end-to-end scale execution, zero errors, and byte caps.
            #[cfg(not(debug_assertions))]
            let report =
                run_scale_qualification_tier(&db_path, WORKSPACE, &fixture, &run_config).unwrap();
            #[cfg(debug_assertions)]
            let report = {
                let frozen_clock = Instant::now();
                run_scale_qualification_tier_with_read_budget_clock(
                    &db_path,
                    WORKSPACE,
                    &fixture,
                    &run_config,
                    move || move || frozen_clock,
                )
                .unwrap()
            };
            assert_eq!(report.workloads.len(), 8);
            for w in &report.workloads {
                assert_eq!(
                    w.failures, 0,
                    "tier {history_count} workload {} had {} failure(s): {:?} (p50={:.2}ms p95={:.2}ms max={:.2}ms)",
                    w.name, w.failures, w.failure_samples, w.p50_ms, w.p95_ms, w.max_ms
                );
                assert_eq!(w.run_p95_ms.len(), 2);
                assert!(
                    w.max_encoded_bytes <= w.max_bytes_bound,
                    "workload {} exceeded surface bound {}: {}",
                    w.name,
                    w.max_bytes_bound,
                    w.max_encoded_bytes
                );
            }
            // Enforce strict wall-clock p95 budgets in optimized builds (and always in the
            // ignored 724/10k/100k qualification matrix) to avoid debug-CI scheduler flakes.
            #[cfg(not(debug_assertions))]
            assert!(
                report.all_within_budget,
                "scale tier {history_count} exceeded budget: {}",
                serde_json::to_string_pretty(&report).unwrap()
            );
        }
    }

    #[test]
    fn measure_workload_records_bounded_failure_samples_with_error_and_position() {
        let metrics = measure_workload("synthetic_errors", 2, 7, 100, 1024, |idx| {
            if idx == 0 || idx == 13 {
                Ok(128)
            } else if idx % 2 == 0 {
                Err(StoreError::Corrupt)
            } else {
                Err(StoreError::Expired)
            }
        });
        assert_eq!(metrics.failures, 12);
        assert_eq!(
            metrics.failure_samples.len(),
            MAX_RECORDED_WORKLOAD_FAILURES
        );
        assert!(!metrics.within_budget);
        assert_eq!(metrics.failure_samples[0].run, 0);
        assert_eq!(metrics.failure_samples[0].iteration, 1);
        assert_eq!(metrics.failure_samples[0].error, "Expired");
        assert!(metrics.failure_samples[0].elapsed_ms >= 0.0);
        assert_eq!(metrics.failure_samples[1].run, 0);
        assert_eq!(metrics.failure_samples[1].iteration, 2);
        assert_eq!(metrics.failure_samples[1].error, "Corrupt");
        assert_eq!(metrics.failure_samples[7].run, 1);
        assert_eq!(metrics.failure_samples[7].iteration, 1);
        assert_eq!(metrics.failure_samples[7].error, "Corrupt");
    }

    #[test]
    fn read_budget_enforces_exact_history_and_search_deadlines() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("budget-deadlines.sqlite");
        let fixture = populate_synthetic_scale_store(
            &db_path,
            WORKSPACE,
            &SyntheticScaleConfig {
                history_count: 80,
                live_count: 5,
            },
        )
        .unwrap();
        let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();

        let cases = [
            (
                "history_page_default_50",
                SchemaV3HistoryQuery {
                    limit: Some(50),
                    ..Default::default()
                },
                Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS),
            ),
            (
                "search_broad_50",
                SchemaV3HistoryQuery {
                    text: fixture.broad_query.clone(),
                    limit: Some(50),
                    ..Default::default()
                },
                Duration::from_millis(SEARCH_WARM_BUDGET_MS),
            ),
        ];

        for (label, query, expected_budget) in cases {
            assert_eq!(
                history_read_budget(&query),
                expected_budget,
                "{label} must retain its accepted warm read budget"
            );

            let base = Instant::now();
            let mut before_first = true;
            let before_deadline =
                query_history_page_with_clock(&store, query.clone(), expected_budget, move || {
                    if std::mem::take(&mut before_first) {
                        base
                    } else {
                        base + expected_budget - Duration::from_millis(1)
                    }
                })
                .unwrap();
            assert!(
                !before_deadline.rows.is_empty(),
                "{label} must succeed before its deadline"
            );

            let mut at_first = true;
            let at_deadline =
                query_history_page_with_clock(&store, query.clone(), expected_budget, move || {
                    if std::mem::take(&mut at_first) {
                        base
                    } else {
                        base + expected_budget
                    }
                });
            assert!(
                matches!(at_deadline, Err(StoreError::Expired)),
                "{label} must expire at {expected_budget:?}, got {at_deadline:?}"
            );

            // Clearing the progress handler on ReadBudget drop leaves direct SQLite reads
            // usable without installing a replacement handler or depending on wall-clock time.
            let cleared_sum: i64 = store
                .conn()
                .query_row(
                    "WITH RECURSIVE work(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM work WHERE n<2000) SELECT sum(n) FROM work",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(cleared_sum, 2_001_000);
        }
    }

    #[test]
    fn scale_qualification_surfaces_expired_samples_and_succeeds_with_decoupled_clock() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("scale-clock.sqlite");
        let fixture = populate_synthetic_scale_store(
            &db_path,
            WORKSPACE,
            &SyntheticScaleConfig {
                history_count: 150,
                live_count: 5,
            },
        )
        .unwrap();
        let run_config = QualificationRunConfig {
            reads_per_workload: 2,
            runs: 1,
        };
        let base = Instant::now();

        // Let the 6 warm-up queries, live_5_read (2), and first_page_cursor seed (1) pass
        // before advancing the injected ReadBudget clock past the 100 ms history budget.
        let calls = Arc::new(AtomicU64::new(0));
        let expired_report = run_scale_qualification_tier_with_read_budget_clock(
            &db_path,
            WORKSPACE,
            &fixture,
            &run_config,
            {
                let calls = Arc::clone(&calls);
                move || {
                    let call_idx = calls.fetch_add(1, Ordering::Relaxed);
                    let mut first = true;
                    move || {
                        if std::mem::take(&mut first) || call_idx < 9 {
                            base
                        } else {
                            base + Duration::from_millis(HISTORY_PAGE_WARM_BUDGET_MS)
                        }
                    }
                }
            },
        )
        .unwrap();

        for name in ["history_page_default_50", "history_page_max_100"] {
            let metrics = expired_report
                .workloads
                .iter()
                .find(|w| w.name == name)
                .unwrap();
            assert_eq!(
                metrics.failures, 2,
                "{name} should record expired iterations"
            );
            assert!(!metrics.within_budget);
            assert_eq!(metrics.failure_samples.len(), 2);
            assert_eq!(metrics.failure_samples[0].run, 0);
            assert_eq!(metrics.failure_samples[0].iteration, 0);
            assert_eq!(metrics.failure_samples[0].error, "Expired");
            assert_eq!(metrics.failure_samples[1].run, 0);
            assert_eq!(metrics.failure_samples[1].iteration, 1);
            assert_eq!(metrics.failure_samples[1].error, "Expired");
        }

        // Decoupling the ReadBudget clock from wall-clock thread preemption completes all
        // eight workloads with zero failures and no recorded failure samples.
        let decoupled_report = run_scale_qualification_tier_with_read_budget_clock(
            &db_path,
            WORKSPACE,
            &fixture,
            &run_config,
            move || move || base,
        )
        .unwrap();
        for w in &decoupled_report.workloads {
            assert_eq!(
                w.failures, 0,
                "workload {} had {:?}",
                w.name, w.failure_samples
            );
            assert!(w.failure_samples.is_empty());
        }
    }

    #[test]
    #[ignore = "full 724/10k/100k qualification matrix (3 runs x 200 reads); run with --release --ignored --nocapture"]
    fn offline_full_scale_qualification_matrix_724_10k_100k() {
        let dir = tempfile::tempdir().unwrap();
        let mut reports = Vec::new();
        for history_count in [724usize, 10_000usize, 100_000usize] {
            let db_path = dir.path().join(format!("matrix-{history_count}.sqlite"));
            let fixture = populate_synthetic_scale_store(
                &db_path,
                WORKSPACE,
                &SyntheticScaleConfig {
                    history_count,
                    live_count: 5,
                },
            )
            .unwrap();
            let report = run_scale_qualification_tier(
                &db_path,
                WORKSPACE,
                &fixture,
                &QualificationRunConfig {
                    reads_per_workload: 200,
                    runs: 3,
                },
            )
            .unwrap();
            assert!(
                report.all_within_budget,
                "matrix tier {history_count} exceeded budget: {}",
                serde_json::to_string_pretty(&report).unwrap()
            );
            reports.push(report);
        }
        println!("{}", serde_json::to_string_pretty(&reports).unwrap());
    }
}
