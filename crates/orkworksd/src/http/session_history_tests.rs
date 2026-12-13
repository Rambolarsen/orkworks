use crate::http::api_auth::{require_api_access, ApiAccess, RENDERER_TOKEN_HEADER};
use crate::session_store::SessionStore;
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    middleware,
    routing::get,
    Router,
};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "history-test-renderer-token";
const WORKSPACE: &str = "/workspace";
const CREATED: &str = "2026-01-01T00:00:00Z";
const PAGE_BYTES: usize = 256 * 1024;

fn document(id: &str, title: &str, status: &str) -> Value {
    let mut metadata =
        crate::test_support::test_session_metadata(id, title, WORKSPACE, status, CREATED, CREATED);
    metadata.harness = "codex".into();
    metadata.repo_root = Some("/fixture/repo".into());
    metadata.branch = Some("recorded".into());
    if status == "ended" {
        metadata.lifecycle = "dead".into();
        metadata.lifecycle_phase = "ended".into();
    } else {
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
    }
    serde_json::to_value(metadata).unwrap()
}

async fn fixture() -> (tempfile::TempDir, Arc<SessionStore>, Router) {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SessionStore::initialize(root.path().to_path_buf(), WORKSPACE.into())
            .await
            .unwrap(),
    );
    let router = Router::new()
        .route(
            "/sessions/history",
            get(super::session_history_handlers::list_history),
        )
        .layer(middleware::from_fn_with_state(
            ApiAccess::enforced(TOKEN.into()),
            require_api_access,
        ))
        .with_state(store.clone());
    (root, store, router)
}

async fn request(
    router: &Router,
    query: &str,
    token: Option<&str>,
    origin: Option<&str>,
) -> (StatusCode, Bytes) {
    let mut request = Request::builder().uri(format!("/sessions/history{query}"));
    if let Some(token) = token {
        request = request.header(RENDERER_TOKEN_HEADER, token);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), PAGE_BYTES + 1)
        .await
        .unwrap();
    (status, bytes)
}

async fn page(router: &Router, query: &str) -> Value {
    let (status, bytes) = request(router, query, Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(bytes.len() <= PAGE_BYTES);
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn history_continues_with_an_opaque_cursor_and_reports_a_changed_generation() {
    let (_root, store, router) = fixture().await;
    for (id, title, status) in [
        ("a", "Typing tests", "ended"),
        ("b", "Typing regression", "ended"),
        ("excluded", "Other task", "ended"),
        ("live", "Typing now", "running"),
    ] {
        store.create(document(id, title, status)).await.unwrap();
    }

    let filter =
        "?state=closed&limit=1&q=typi&harness=codex&repository=%2Ffixture%2Frepo&branch=recorded";
    let first = page(&router, filter).await;
    assert_eq!(first["rows"].as_array().unwrap().len(), 1);
    assert_eq!(first["rows"][0]["id"], "b");
    assert_eq!(first["rows"][0]["createdAt"], CREATED);
    assert_eq!(first["rows"][0]["organizationRevision"], "0");
    assert_eq!(first["hasMore"], true);
    let cursor = first["cursor"].as_str().unwrap();
    assert!(!cursor.is_empty() && cursor.len() <= 2048);
    assert!(cursor
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)));
    let next = format!("{filter}&cursor={cursor}");
    let last = page(&router, &next).await;
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    assert_eq!(last["rows"][0]["id"], "a");
    assert_eq!(last["generation"], first["generation"]);
    assert_eq!(last["hasMore"], false);
    assert!(last["cursor"].is_null());

    store
        .create(document("c", "Typing backlog", "ended"))
        .await
        .unwrap();
    let (status, body) = request(&router, &next, Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
        "history_changed"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn history_rejects_bad_requests_and_reports_an_unavailable_store() {
    let (_root, store, router) = fixture().await;
    let oversized = format!("?cursor={}", "A".repeat(2049));
    for query in [
        "?cursor=invalid%21",
        "?cursor=",
        "?limit=101",
        "?state=active",
        &oversized,
    ] {
        let (status, body) = request(&router, query, Some(TOKEN), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
            "invalid_history_query"
        );
    }
    store.close().await.unwrap();
    let (status, body) = request(&router, "", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
        "history_unavailable"
    );
}

#[tokio::test]
async fn history_byte_limit_still_allows_paging_to_the_last_row() {
    let (_root, store, router) = fixture().await;
    let escaped = "\u{1}".repeat(2000);
    for n in 0..64 {
        let mut value = document(&format!("row-{n:02}"), "Escaped fields", "ended");
        for field in [
            "label",
            "summary",
            "repoRoot",
            "branch",
            "harnessId",
            "modelId",
        ] {
            value[field] = serde_json::json!(&escaped);
        }
        value["branch"] = serde_json::json!(&escaped[..56]);
        store.create(value).await.unwrap();
    }
    let first = page(&router, "?limit=100").await;
    let first_rows = first["rows"].as_array().unwrap();
    assert!(!first_rows.is_empty() && first_rows.len() < 64);
    assert_eq!(first["hasMore"], true);
    let cursor = first["cursor"].as_str().unwrap();
    let first_excluded = page(&router, &format!("?limit=1&cursor={cursor}")).await;
    let mut overfilled = first.clone();
    overfilled["rows"]
        .as_array_mut()
        .unwrap()
        .push(first_excluded["rows"][0].clone());
    overfilled["cursor"] = first_excluded["cursor"].clone();
    overfilled["hasMore"] = first_excluded["hasMore"].clone();
    let overfilled_bytes = serde_json::to_vec(&overfilled).unwrap().len();
    assert!(
        overfilled_bytes > PAGE_BYTES,
        "another row still fits the page ({overfilled_bytes} bytes)"
    );

    let second = page(&router, &format!("?limit=100&cursor={cursor}")).await;
    let second_rows = second["rows"].as_array().unwrap();
    assert_eq!(second["hasMore"], false);
    let ids: Vec<_> = first_rows
        .iter()
        .chain(second_rows)
        .map(|row| {
            assert!(serde_json::to_vec(row).unwrap().len() <= 8 * 1024);
            assert_eq!(row["previewTruncated"], true);
            row["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        ids,
        (0..64)
            .rev()
            .map(|n| format!("row-{n:02}"))
            .collect::<Vec<_>>()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn history_uses_the_existing_renderer_authorization_and_origin_checks() {
    let (_root, store, router) = fixture().await;
    assert_eq!(
        request(&router, "", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&router, "", Some(TOKEN), Some("https://example.invalid"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&router, "", Some(TOKEN), Some("http://127.0.0.1:5173"))
            .await
            .0,
        StatusCode::OK
    );
    store.close().await.unwrap();
}
