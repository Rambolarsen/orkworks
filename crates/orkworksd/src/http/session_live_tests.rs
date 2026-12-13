use super::session_live_handlers::{list_live, LivePhase, LiveSession, LiveSnapshot};
use crate::http::api_auth::{require_api_access, ApiAccess, RENDERER_TOKEN_HEADER};
use crate::session_store::SessionStore;
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    middleware,
    routing::get,
    Extension, Router,
};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "live-summary-test-renderer";
const WORKSPACE: &str = "/workspace";
const CREATED: &str = "2026-01-01T00:00:00Z";

fn captured(id: &str, phase: LivePhase) -> LiveSession {
    LiveSession {
        id: id.into(),
        created_at: CREATED.into(),
        phase,
    }
}

async fn open_store() -> (tempfile::TempDir, Arc<SessionStore>) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::initialize(root.path().into(), WORKSPACE.into())
        .await
        .unwrap();
    (root, Arc::new(store))
}

async fn insert(store: &SessionStore, id: &str, ended: bool) {
    let mut metadata = crate::test_support::test_session_metadata(
        id,
        &"\u{1}".repeat(500),
        WORKSPACE,
        if ended { "ended" } else { "running" },
        CREATED,
        CREATED,
    );
    metadata.lifecycle = if ended { "dead" } else { "alive" }.into();
    metadata.lifecycle_phase = if ended { "ended" } else { "active" }.into();
    metadata.summary = Some("\u{1}".repeat(500));
    store
        .create(serde_json::to_value(metadata).unwrap())
        .await
        .unwrap();
}

fn router(store: &Arc<SessionStore>, capture: Option<Vec<LiveSession>>) -> Router {
    let router = Router::new().route("/sessions/live", get(list_live));
    let router = match capture {
        Some(sessions) => router.layer(Extension(Arc::new(LiveSnapshot {
            store: store.clone(),
            sessions,
        }))),
        None => router,
    };
    router.layer(middleware::from_fn_with_state(
        ApiAccess::enforced(TOKEN.into()),
        require_api_access,
    ))
}

async fn request(router: Router, token: Option<&str>, origin: Option<&str>) -> (StatusCode, Bytes) {
    let mut request = Request::builder().uri("/sessions/live?id=uncaptured");
    if let Some(token) = token {
        request = request.header(RENDERER_TOKEN_HEADER, token);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = router
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 32 * 1024 * 1024)
        .await
        .unwrap();
    (status, body)
}

#[tokio::test]
async fn live_returns_every_captured_row_beyond_the_history_page_limits() {
    let (_root, store) = open_store().await;
    let mut capture = Vec::new();
    insert(&store, "pending", true).await;
    capture.push(captured("pending", LivePhase::Ending));
    for index in 0..101 {
        let id = format!("running-{index:03}");
        insert(&store, &id, false).await;
        capture.push(captured(&id, LivePhase::Active));
    }
    insert(&store, "uncaptured", false).await;
    insert(&store, "history", true).await;
    let count = capture.len();
    let (status, bytes) = request(router(&store, Some(capture)), Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(bytes.len() > 256 * 1024);
    assert!(bytes.len() <= 8 * 1024 * count + 16 * 1024);
    let view: Value = serde_json::from_slice(&bytes).unwrap();
    let rows = view["rows"].as_array().unwrap();
    assert_eq!(rows.len(), count);
    for (index, row) in rows[..101].iter().enumerate() {
        assert_eq!(row["id"], format!("running-{:03}", 100 - index));
        assert_eq!(row["lifecyclePhase"], "active");
        assert_eq!(row["createdAt"], CREATED);
        assert_eq!(row["revision"], "1");
        assert_eq!(row["organizationRevision"], "0");
        assert_eq!(row["previewTruncated"], true);
    }
    let pending = rows.last().unwrap();
    assert_eq!(pending["id"], "pending");
    assert_eq!(pending["lifecyclePhase"], "ending");
    assert!(rows
        .iter()
        .all(|row| serde_json::to_vec(row).unwrap().len() <= 8192));
    store.close().await.unwrap();
}

#[tokio::test]
async fn live_fails_closed_on_missing_stale_duplicate_or_unavailable_captures() {
    let (_root, store) = open_store().await;
    insert(&store, "running", false).await;
    let mut stale = captured("running", LivePhase::Active);
    stale.created_at = "2026-01-02T00:00:00Z".into();

    for capture in [
        None,
        Some(vec![
            captured("running", LivePhase::Active),
            captured("absent", LivePhase::Active),
        ]),
        Some(vec![stale]),
        Some(vec![
            captured("running", LivePhase::Active),
            captured("running", LivePhase::Ending),
        ]),
    ] {
        let (status, body) = request(router(&store, capture), Some(TOKEN), None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            serde_json::json!({
                "reasonCode": "live_sessions_unavailable"
            })
        );
    }

    let (status, body) = request(router(&store, Some(vec![])), Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["rows"],
        serde_json::json!([])
    );

    store.close().await.unwrap();
    assert_eq!(
        request(router(&store, Some(vec![])), Some(TOKEN), None)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn live_uses_renderer_access_checks_and_rejects_an_over_budget_capture() {
    let (_root, store) = open_store().await;
    let capture = (0..4095)
        .map(|n| captured(&format!("live-{n}"), LivePhase::Active))
        .collect();
    let router = router(&store, Some(capture));
    assert_eq!(
        request(router.clone(), None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(router.clone(), Some(TOKEN), Some("https://example.invalid"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, body) = request(router, Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        serde_json::json!({
            "reasonCode": "live_sessions_too_large"
        })
    );
    store.close().await.unwrap();
}
