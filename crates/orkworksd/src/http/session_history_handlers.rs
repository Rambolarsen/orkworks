//! History-page transport for a store already selected by the workspace owner.
//! Mounting the route belongs to the negotiated storage cutover.

use crate::session_store::{
    Cursor, HistoryQuery, SessionStore, StoreError, HISTORY_PAGE_MAX_BYTES,
};
use axum::{
    extract::{Query, State},
    http::{header::CONTENT_TYPE, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use std::sync::Arc;

const MAX_QUERY_BYTES: usize = 48 * 1024; // Three 4 KiB filters plus an escaped cursor and search text.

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
