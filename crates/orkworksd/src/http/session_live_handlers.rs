//! Live summary transport for an exact inventory supplied by the workspace owner.
//! The negotiated route's owner must capture the runtime set and validate its
//! workspace binding before publication.

use crate::{
    session_archive::is_valid_session_id,
    session_store::{
        SessionStore, StoreError, Summary, LIVE_RESPONSE_MAX_BYTES, LIVE_RESPONSE_MAX_ROWS,
        SESSION_SUMMARY_MAX_BYTES,
    },
};
use axum::{
    body::Bytes,
    http::{header::CONTENT_TYPE, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Serialize;
use std::{collections::HashSet, sync::Arc};

pub(crate) struct LiveSnapshot {
    pub(crate) store: Arc<SessionStore>,
    pub(crate) sessions: Vec<LiveSession>,
}

pub(crate) struct LiveSession {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) phase: LivePhase,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LivePhase {
    Creating,
    Active,
    Ending,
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

impl LiveSnapshot {
    async fn encode(&self) -> Result<Bytes, StoreError> {
        if self.sessions.len() > LIVE_RESPONSE_MAX_ROWS {
            return Err(StoreError::TooLarge);
        }
        let mut ids = Vec::new();
        let mut unique_ids = HashSet::new();
        for session in &self.sessions {
            if !is_valid_session_id(&session.id) || !unique_ids.insert(session.id.as_str()) {
                return Err(StoreError::Conflict);
            }
            ids.push(session.id.clone());
        }

        self.store
            .encode_live(ids, |summaries| self.encode_rows(summaries))
            .await
            .map(Bytes::from_owner)
    }

    fn encode_rows(&self, summaries: Vec<Summary>) -> Result<Vec<u8>, StoreError> {
        let count = self.sessions.len();
        if summaries.len() != count {
            return Err(StoreError::Conflict);
        }
        let mut encoded_len = br#"{"rows":[]}"#.len() + count.saturating_sub(1);
        let mut rows = Vec::new();
        for (summary, captured) in summaries.into_iter().zip(&self.sessions) {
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
}

pub(crate) async fn list_live(snapshot: Option<Extension<Arc<LiveSnapshot>>>) -> Response {
    let result = match snapshot {
        Some(Extension(snapshot)) => snapshot.encode().await,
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
