//! Desktop-private, profile-wide authority inspection and revocation.
//! No grant creation, provider preparation or dispatch is enabled here.
use crate::{
    privacy_authority::{Error, Revision, Snapshot, Store},
    AppState,
};
use axum::{
    extract::DefaultBodyLimit,
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokeAllRequest {
    // Explicit null identifies the missing document; absence is not a revision.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    revision: Option<Revision>,
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/privacy/authority", get(inspect))
        .route("/privacy/authority/revoke-all", post(revoke_all))
        .layer(DefaultBodyLimit::max(1024))
        .route_layer(middleware::from_fn(super::api_auth::require_desktop_access))
}

async fn inspect(store: Option<Extension<Arc<Store>>>) -> Response {
    let Some(Extension(store)) = store else {
        return failure(Error::Unavailable);
    };
    match tokio::task::spawn_blocking(move || {
        store
            .inspect()
            .map(|snapshot| snapshot_response(snapshot, store.locally_denied()))
    })
    .await
    {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

async fn revoke_all(
    store: Option<Extension<Arc<Store>>>,
    Json(request): Json<RevokeAllRequest>,
) -> Response {
    let Some(Extension(store)) = store else {
        return failure(Error::Unavailable);
    };
    match tokio::task::spawn_blocking(move || {
        store
            .revoke_all(request.revision)
            .map(|snapshot| snapshot_response(snapshot, store.locally_denied()))
    })
    .await
    {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

fn snapshot_response(snapshot: Snapshot, locally_denied: bool) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "revision": snapshot.revision,
            "grants": snapshot.grants,
            "locallyDenied": locally_denied,
        })),
    )
        .into_response()
}

fn failure(error: Error) -> Response {
    let (status, code) = match error {
        Error::Conflict => (StatusCode::CONFLICT, "revision_conflict"),
        Error::Invalid => (StatusCode::SERVICE_UNAVAILABLE, "invalid_authority"),
        Error::RecoveryRequired(_) => (StatusCode::SERVICE_UNAVAILABLE, "recovery_required"),
        Error::Unavailable | Error::Limit => {
            (StatusCode::SERVICE_UNAVAILABLE, "authority_unavailable")
        }
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"error": code})),
    )
        .into_response()
}
