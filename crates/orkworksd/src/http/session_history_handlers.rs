//! History and detail reads from a store already selected by the workspace owner.
//! Mounting these routes belongs to the negotiated storage cutover.

use crate::metadata::session_transactions::RevisionedSession;
use crate::session_archive::is_valid_session_id;
use crate::session_store::{
    Cursor, DetailAvailability, DetailAvailabilityInput, DetailAvailabilityResolver, HistoryQuery,
    RecordedFacts, SessionStore, StoreError, HISTORY_PAGE_MAX_BYTES,
};
use axum::{
    extract::{FromRef, Path, Query, State},
    http::{header::CONTENT_TYPE, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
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
    recorded: RecordedFacts,
    organization: DetailOrganization,
    availability: DetailAvailability,
}

#[derive(Serialize)]
struct DetailOrganization {
    state: String,
    revision: String,
}

#[derive(Clone)]
pub(crate) struct DetailHandlerState {
    pub(crate) store: Arc<SessionStore>,
    pub(crate) resolver: Arc<dyn DetailAvailabilityResolver>,
}

impl FromRef<DetailHandlerState> for Arc<SessionStore> {
    fn from_ref(state: &DetailHandlerState) -> Self {
        Arc::clone(&state.store)
    }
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

fn encode_detail(detail: SessionDetail) -> Result<Response, DetailError> {
    let bytes = serde_json::to_vec(&detail).map_err(|_| DetailError::Unavailable)?;
    if bytes.len() > MAX_DETAIL_BYTES {
        return Err(DetailError::TooLarge);
    }
    Ok(([(CONTENT_TYPE, "application/json")], bytes).into_response())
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
    let parsed: RevisionedSession =
        serde_json::from_value(record.document.clone()).map_err(|_| DetailError::Unavailable)?;
    encode_detail(SessionDetail {
        document: record.document,
        recorded: RecordedFacts::from_metadata(&parsed.metadata),
        organization: DetailOrganization {
            state: record.state,
            revision: record.organization_revision,
        },
        availability: DetailAvailability::not_checked(),
    })
}

pub(crate) async fn get_session_detail_with_availability(
    State(state): State<DetailHandlerState>,
    Path(id): Path<String>,
) -> Result<Response, DetailError> {
    if !is_valid_session_id(&id) {
        return Err(DetailError::InvalidId);
    }
    let record = state
        .store
        .organization_state(id)
        .await?
        .ok_or(DetailError::NotFound)?;
    let parsed: RevisionedSession =
        serde_json::from_value(record.document.clone()).map_err(|_| DetailError::Unavailable)?;
    let recorded = RecordedFacts::from_metadata(&parsed.metadata);
    let (metadata_root, workspace_root) = state.store.location();
    let input = DetailAvailabilityInput {
        metadata: parsed.metadata,
        organization_state: record.state.clone(),
        metadata_root: metadata_root.to_path_buf(),
        workspace_root: PathBuf::from(workspace_root),
        managed_worktree_removed: None,
    };
    let resolver = Arc::clone(&state.resolver);
    let availability = tokio::task::spawn_blocking(move || resolver.resolve(&input))
        .await
        .map_err(|_| DetailError::Unavailable)?;
    encode_detail(SessionDetail {
        document: record.document,
        recorded,
        organization: DetailOrganization {
            state: record.state,
            revision: record.organization_revision,
        },
        availability,
    })
}
