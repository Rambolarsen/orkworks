//! History and detail reads from a store already selected by the workspace owner.
//! Mounting these routes belongs to the negotiated storage cutover.

use crate::session_archive::is_valid_session_id;
use crate::session_store::{
    Cursor, HistoryQuery, SessionStore, StoreError, HISTORY_PAGE_MAX_BYTES,
};
use axum::{
    extract::{Path, Query, State},
    http::{header::CONTENT_TYPE, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

const MAX_QUERY_BYTES: usize = 48 * 1024; // Three 4 KiB filters plus an escaped cursor and search text.
const MAX_DETAIL_BYTES: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryParams {
    state: Option<String>,
    harness: Option<String>,
    repository: Option<String>,
    branch: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

enum HistoryError {
    InvalidQuery,
    Changed,
    TooLarge,
    Unavailable,
}

impl From<StoreError> for HistoryError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Invalid(_) => Self::InvalidQuery,
            StoreError::Conflict => Self::Changed,
            StoreError::TooLarge => Self::TooLarge,
            _ => Self::Unavailable,
        }
    }
}

impl IntoResponse for HistoryError {
    fn into_response(self) -> Response {
        let (status, reason) = match self {
            Self::InvalidQuery => (StatusCode::BAD_REQUEST, "invalid_history_query"),
            Self::Changed => (StatusCode::CONFLICT, "history_changed"),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "history_too_large"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "history_unavailable"),
        };
        (status, Json(serde_json::json!({ "reasonCode": reason }))).into_response()
    }
}

async fn read_page(store: &SessionStore, uri: &Uri) -> Result<Vec<u8>, HistoryError> {
    if uri
        .query()
        .is_some_and(|query| query.len() > MAX_QUERY_BYTES)
    {
        return Err(HistoryError::InvalidQuery);
    }
    let Query(params) =
        Query::<HistoryParams>::try_from_uri(uri).map_err(|_| HistoryError::InvalidQuery)?;
    let cursor = params
        .cursor
        .as_deref()
        .map(Cursor::from_token)
        .transpose()?;
    let page = store
        .history(HistoryQuery {
            state: params.state,
            harness: params.harness,
            repository: params.repository,
            branch: params.branch,
            text: params.q.unwrap_or_default(),
            limit: params.limit,
            cursor,
        })
        .await?;
    let bytes = page.encode()?;
    if bytes.len() > HISTORY_PAGE_MAX_BYTES {
        return Err(HistoryError::TooLarge);
    }
    Ok(bytes)
}

pub(crate) async fn list_history(State(store): State<Arc<SessionStore>>, uri: Uri) -> Response {
    match read_page(&store, &uri).await {
        Ok(bytes) => ([(CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(error) => error.into_response(),
    }
}

#[derive(Serialize)]
struct SessionDetail {
    document: Value,
    organization: DetailOrganization,
    availability: Value,
}

#[derive(Serialize)]
struct DetailOrganization {
    state: String,
    revision: String,
}

pub(crate) enum DetailError {
    InvalidId,
    NotFound,
    TooLarge,
    Unavailable,
}

impl From<StoreError> for DetailError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::TooLarge => Self::TooLarge,
            _ => Self::Unavailable,
        }
    }
}

impl IntoResponse for DetailError {
    fn into_response(self) -> Response {
        let (status, reason) = match self {
            Self::InvalidId => (StatusCode::BAD_REQUEST, "invalid_session_id"),
            Self::NotFound => (StatusCode::NOT_FOUND, "session_not_found"),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "session_detail_too_large"),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "session_detail_unavailable",
            ),
        };
        (status, Json(serde_json::json!({ "reasonCode": reason }))).into_response()
    }
}

pub(crate) async fn get_session_detail(
    State(store): State<Arc<SessionStore>>,
    Path(id): Path<String>,
) -> Result<Response, DetailError> {
    if !is_valid_session_id(&id) {
        return Err(DetailError::InvalidId);
    }
    let record = store
        .organization_state(id)
        .await?
        .ok_or(DetailError::NotFound)?;
    let detail = SessionDetail {
        document: record.document,
        organization: DetailOrganization {
            state: record.state,
            revision: record.organization_revision,
        },
        // Stored references are historical evidence. Resource validation belongs
        // to the selected-resource owners when the negotiated route is mounted.
        availability: serde_json::json!({
            "worktree": "not_checked",
            "plan": "not_checked",
            "replay": "not_checked",
            "nativeResume": "not_checked",
        }),
    };
    let bytes = serde_json::to_vec(&detail).map_err(|_| DetailError::Unavailable)?;
    if bytes.len() > MAX_DETAIL_BYTES {
        return Err(DetailError::TooLarge);
    }
    Ok(([(CONTENT_TYPE, "application/json")], bytes).into_response())
}
