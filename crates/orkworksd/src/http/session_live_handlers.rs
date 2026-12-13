//! Live summary transport for IDs supplied by the workspace's runtime inventory.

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

pub(crate) struct LiveRead {
    pub(crate) owner: Arc<SessionWrites>,
    pub(crate) ids: Vec<String>,
}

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

fn encode_rows(summaries: Vec<Summary>, sessions: &[LiveSession]) -> Result<Vec<u8>, StoreError> {
    let count = sessions.len();
    if summaries.len() != count {
        return Err(StoreError::Conflict);
    }
    let mut encoded_len = br#"{"rows":[]}"#.len() + count.saturating_sub(1);
    let mut rows = Vec::new();
    for (summary, captured) in summaries.into_iter().zip(sessions) {
        if summary.id != captured.id || summary.created_at != captured.created_at {
            return Err(StoreError::Conflict);
        }
        let row = LiveRow {
            summary,
            lifecycle_phase: captured.phase,
        };
        let row_len = serde_json::to_vec(&row)?.len();
        if row_len > SESSION_SUMMARY_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        encoded_len += row_len;
        rows.push(row);
    }
    rows.sort_unstable_by(|a, b| {
        b.summary
            .recency
            .cmp(&a.summary.recency)
            .then_with(|| b.summary.id.cmp(&a.summary.id))
    });
    if encoded_len > LIVE_RESPONSE_MAX_BYTES {
        return Err(StoreError::TooLarge);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(encoded_len)
        .map_err(|_| StoreError::TooLarge)?;
    serde_json::to_writer(&mut bytes, &LiveResponse { rows })?;
    Ok(bytes)
}

pub(crate) async fn list_live(read: Option<Extension<Arc<LiveRead>>>) -> Response {
    let result = match read {
        Some(Extension(read)) => read
            .owner
            .encode_live(&read.ids, encode_rows)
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
