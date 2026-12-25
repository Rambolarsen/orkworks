//! Session reads, chosen per request by how the open workspace keeps its sessions.
//! A SQLite workspace answers clients that declare protocol 2: the running sessions
//! as before, and everything else as pages. A JSON workspace keeps protocol 1.
use super::{
    api_auth::request_origin_allowed,
    session_handlers::{list_sessions, ListSessionsQuery},
    session_history_handlers::{history, read_detail},
    session_live_handlers::{list_live, subscribe_v2, SessionSocket},
    session_read_protocol::{
        negotiate_from_headers, storage_mismatch, subscribes_to_session_rows,
        subscription_declares_v2, StorageFormatVersion,
    },
};
use crate::session_application::{sql_writes::SessionWrites, SessionApplication};
use crate::session_store::OpeningNotices;
use crate::{
    metadata::{session_reader::SessionReader, session_storage::SessionStorage},
    workspace_updates, AppState,
};
use axum::{
    extract::{ws::rejection::WebSocketUpgradeRejection, Path, Query, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::Serialize;
use std::{future::Future, sync::Arc};
use tokio::sync::Semaphore;

/// One renderer and its overlapping reconnect or workspace switch.
const PAGED_STREAMS: usize = 2;
const SWITCH_RETRIES: usize = 3;

#[derive(Clone)]
struct PagedStreamSlots(Arc<Semaphore>);

pub(crate) fn routes() -> Router<Arc<AppState>> {
    let slots = PagedStreamSlots(Arc::new(Semaphore::new(PAGED_STREAMS)));
    Router::new()
        .route("/sessions", get(sessions))
        .route("/sessions/live", get(live))
        .route("/sessions/history", get(history_page))
        .route("/sessions/:id", get(detail))
        .route("/workspace/storage", get(storage_notices))
        .route("/workspace/updates", get(updates).layer(Extension(slots)))
}

enum Reads {
    NoWorkspace,
    Json,
    /// `None` while the workspace cannot answer, which is not a JSON workspace.
    Sql(Option<Arc<SessionWrites>>),
}

impl Reads {
    fn of(state: &Arc<AppState>) -> Self {
        let is_sql = {
            let workspace = state.workspace.lock().unwrap();
            match workspace.as_ref() {
                None => return Self::NoWorkspace,
                Some(ws) => ws.metadata.session_storage() == SessionStorage::ActivatedSql,
            }
        };
        if is_sql {
            Self::Sql(SessionApplication::new(state.clone()).sql_writes())
        } else {
            Self::Json
        }
    }
}

fn unavailable() -> Response {
    let body = Json(serde_json::json!({ "reasonCode": "session_storage_unavailable" }));
    (StatusCode::SERVICE_UNAVAILABLE, body).into_response()
}

/// The open workspace's store, for a client that reads pages.
fn paged(state: &Arc<AppState>, headers: &HeaderMap) -> Result<Arc<SessionWrites>, Response> {
    match Reads::of(state) {
        Reads::NoWorkspace => Err(unavailable()),
        Reads::Json => Err(storage_mismatch().into_response()),
        Reads::Sql(owner) => {
            negotiate_from_headers(StorageFormatVersion::Format2Sqlite, headers)
                .map_err(IntoResponse::into_response)?;
            owner.ok_or_else(unavailable)
        }
    }
}

/// An answer read from a workspace that was left meanwhile is not the open one's.
fn if_still_open(owner: &SessionWrites, response: Response) -> Response {
    if owner.is_open() {
        response
    } else {
        unavailable()
    }
}

/// Complete rows. In a SQLite workspace these are the running sessions only, so a
/// client that expects the whole history here is told to upgrade.
async fn sessions(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    negotiated(&state, &headers, || async {
        match Query::<ListSessionsQuery>::try_from_uri(&uri) {
            Ok(query) => {
                let rows = list_sessions(State(state.clone()), query).await;
                rows.into_response()
            }
            Err(rejection) => rejection.into_response(),
        }
    })
    .await
}

/// Reads again if the workspace changed under `read`: the client may not be able to
/// use what the new one answers.
async fn negotiated<F: Future<Output = Response>>(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    read: impl Fn() -> F,
) -> Response {
    for _ in 0..SWITCH_RETRIES {
        // Held through the read, so that its address stays its own.
        let before = open_reader(state);
        let format = match Reads::of(state) {
            Reads::Sql(_) => Some(StorageFormatVersion::Format2Sqlite),
            Reads::Json => Some(StorageFormatVersion::Format1Legacy),
            Reads::NoWorkspace => None,
        };
        if let Some(format) = format {
            if let Err(error) = negotiate_from_headers(format, headers) {
                return error.into_response();
            }
        }
        let response = read().await;
        let is_same = match (&before, &open_reader(state)) {
            (Some(before), Some(now)) => Arc::ptr_eq(before, now),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return response;
        }
    }
    unavailable()
}

fn open_reader(state: &AppState) -> Option<Arc<SessionReader>> {
    let workspace = state.workspace.lock().unwrap();
    workspace.as_ref().map(|ws| ws.metadata.session_reader())
}

async fn live(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    match paged(&state, &headers) {
        // Checks the workspace itself, around its read.
        Ok(owner) => list_live(Some(Extension(owner))).await,
        Err(refusal) => refusal,
    }
}

async fn history_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    match paged(&state, &headers) {
        Ok(owner) => if_still_open(&owner, history(owner.store(), &uri).await),
        Err(refusal) => refusal,
    }
}

async fn detail(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let owner = match paged(&state, &headers) {
        Ok(owner) => owner,
        Err(refusal) => return refusal,
    };
    let read = read_detail(&owner, state.harness_catalog.clone(), id).await;
    if_still_open(&owner, read.into_response())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceStorage {
    session_read_protocol: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    opening: Option<OpeningNotices>,
}

/// How the open workspace keeps its sessions, and what opening it left behind.
async fn storage_notices(State(state): State<Arc<AppState>>) -> Response {
    let (format, opening) = match Reads::of(&state) {
        Reads::Json => (StorageFormatVersion::Format1Legacy, None),
        Reads::Sql(Some(owner)) => (
            StorageFormatVersion::Format2Sqlite,
            Some(owner.store().notices()),
        ),
        Reads::NoWorkspace | Reads::Sql(None) => return unavailable(),
    };
    Json(WorkspaceStorage {
        session_read_protocol: format.read_protocol(),
        opening,
    })
    .into_response()
}

/// Two streams serve a SQLite workspace. The plain protocol-2 one carries summaries
/// of running sessions and tells when loaded pages are out of date. Adding the
/// `capability` parameter selects the complete rows and recommendation changes.
async fn updates(
    State(state): State<Arc<AppState>>,
    Extension(PagedStreamSlots(slots)): Extension<PagedStreamSlots>,
    headers: HeaderMap,
    uri: Uri,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if !request_origin_allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match Reads::of(&state) {
        Reads::Sql(_) if subscribes_to_session_rows(&uri) => {}
        Reads::Sql(owner) => {
            let access = owner.map(|owner| Extension(SessionSocket::sharing(owner, slots)));
            return subscribe_v2(access, headers, uri, socket).await;
        }
        Reads::Json if subscription_declares_v2(&uri) => {
            return storage_mismatch().into_response();
        }
        Reads::Json => {}
        Reads::NoWorkspace => return StatusCode::CONFLICT.into_response(),
    }
    let query = match Query::<workspace_updates::Subscription>::try_from_uri(&uri) {
        Ok(query) => query,
        Err(rejection) => return rejection.into_response(),
    };
    match socket {
        Ok(socket) => workspace_updates::subscribe(State(state), query, headers, socket).await,
        Err(rejection) => rejection.into_response(),
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "session_read_routes_tests.rs"]
mod tests;
