//! Live summary transport for the workspace runtime inventory.

mod socket;
mod updates;
#[allow(unused_imports)] // The production routing gate remains closed.
pub(crate) use socket::{subscribe_v2, SessionSocket};
#[allow(unused_imports)] // The connection owner will use this after qualification.
pub(crate) use updates::SessionUpdateSource;

use crate::{
    session_application::sql_writes::{
        live_read::{LivePhase, LiveSession},
        SessionWrites,
    },
    session_store::{StoreError, Summary, LIVE_RESPONSE_MAX_BYTES, SESSION_SUMMARY_MAX_BYTES},
};
use axum::{
    body::Bytes,
    http::{header::CONTENT_TYPE, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Serialize;
use std::sync::Arc;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveRow {
    #[serde(flatten)]
    summary: Summary,
    lifecycle_phase: LivePhase,
}

#[derive(Serialize)]
struct LiveResponse {
    rows: Vec<LiveRow>,
}

fn live_rows(
    summaries: Vec<Summary>,
    sessions: &[LiveSession],
) -> Result<Vec<LiveRow>, StoreError> {
    if summaries.len() != sessions.len() {
        return Err(StoreError::Conflict);
    }
    summaries
        .into_iter()
        .zip(sessions)
        .map(|(summary, captured)| {
            if summary.id != captured.id || summary.created_at != captured.created_at {
                return Err(StoreError::Conflict);
            }
            Ok(LiveRow {
                summary,
                lifecycle_phase: captured.phase,
            })
        })
        .collect()
}

fn encode_row(row: &LiveRow) -> Result<Vec<u8>, StoreError> {
    let bytes = serde_json::to_vec(row)?;
    if bytes.len() > SESSION_SUMMARY_MAX_BYTES {
        return Err(StoreError::TooLarge);
    }
    Ok(bytes)
}

fn encode_rows(
    summaries: Vec<Summary>,
    sessions: &[LiveSession],
    _: i64,
) -> Result<Vec<u8>, StoreError> {
    let mut rows = live_rows(summaries, sessions)?;
    let mut encoded_len = br#"{"rows":[]}"#.len() + rows.len().saturating_sub(1);
    for row in &rows {
        encoded_len += encode_row(row)?.len();
    }
    rows.sort_unstable_by(|a, b| {
        b.summary
            .recency
            .cmp(&a.summary.recency)
            .then_with(|| b.summary.id.cmp(&a.summary.id))
    });
    encode_bounded(&LiveResponse { rows }, encoded_len)
}

fn encode_bounded(value: &impl Serialize, encoded_len: usize) -> Result<Vec<u8>, StoreError> {
    if encoded_len > LIVE_RESPONSE_MAX_BYTES {
        return Err(StoreError::TooLarge);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(encoded_len)
        .map_err(|_| StoreError::TooLarge)?;
    serde_json::to_writer(&mut bytes, value)?;
    Ok(bytes)
}

pub(crate) async fn list_live(read: Option<Extension<Arc<SessionWrites>>>) -> Response {
    let result = match read {
        Some(Extension(owner)) => owner
            .encode_live([], encode_rows)
            .await
            .map(Bytes::from_owner),
        None => Err(StoreError::Unavailable),
    };
    match result {
        Ok(bytes) => ([(CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(error) => {
            let (status, reason) = match error {
                StoreError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "live_sessions_too_large"),
                _ => (StatusCode::SERVICE_UNAVAILABLE, "live_sessions_unavailable"),
            };
            (status, Json(serde_json::json!({ "reasonCode": reason }))).into_response()
        }
    }
}
