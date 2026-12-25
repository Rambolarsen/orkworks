use super::session_live_handlers::{list_live, SessionUpdateSource};
use crate::http::api_auth::{require_api_access, ApiAccess, RENDERER_TOKEN_HEADER};
use crate::session_application::sql_writes::SessionWrites;
use crate::{session_store::SessionStore, AppState};
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    middleware,
    routing::get,
    Extension, Router,
};
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Arc, task::Poll};
use tower::ServiceExt;

const TOKEN: &str = "live-summary-test-renderer";
const CREATED: &str = "2026-01-01T00:00:00Z";

async fn insert(store: &SessionStore, id: &str, ended: bool) {
    let mut metadata = crate::test_support::test_session_metadata(
        id,
        &"\u{1}".repeat(500),
        store.location().1,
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

fn router(fixture: &Fixture, with_owner: bool) -> Router {
    let router = Router::new().route("/sessions/live", get(list_live));
    let router = if with_owner {
        router.layer(Extension(fixture.owner.clone()))
    } else {
        router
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
    let fixture = Fixture::open().await;
    insert(&fixture.store, "pending", true).await;
    fixture.install("pending", "ending", CREATED);
    for index in 0..101 {
        let id = format!("running-{index:03}");
        insert(&fixture.store, &id, false).await;
        fixture.install(&id, "active", CREATED);
    }
    insert(&fixture.store, "uncaptured", false).await;
    insert(&fixture.store, "history", true).await;
    fixture.install("history", "ended", CREATED);
    insert(&fixture.store, "creating", false).await;
    fixture.install("creating", "creating", CREATED);
    let count = 103;
    let (status, bytes) = request(router(&fixture, true), Some(TOKEN), None).await;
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
    let pending = &rows[101];
    assert_eq!(pending["id"], "pending");
    assert_eq!(pending["lifecyclePhase"], "ending");
    assert_eq!(rows[102]["id"], "creating");
    assert_eq!(rows[102]["lifecyclePhase"], "creating");
    assert!(rows
        .iter()
        .all(|row| serde_json::to_vec(row).unwrap().len() <= 8192));
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn live_fails_closed_on_missing_stale_unbound_or_unavailable_captures() {
    let fixture = Fixture::open().await;
    assert_unavailable(request(router(&fixture, false), Some(TOKEN), None).await);

    fixture.install("missing-record", "active", CREATED);
    assert_unavailable(request(router(&fixture, true), Some(TOKEN), None).await);
    fixture
        .state
        .sessions
        .lock()
        .unwrap()
        .remove("missing-record");

    insert(&fixture.store, "stale", false).await;
    fixture.install("stale", "active", "2026-01-02T00:00:00Z");
    assert_unavailable(request(router(&fixture, true), Some(TOKEN), None).await);
    fixture.state.sessions.lock().unwrap().remove("stale");

    insert(&fixture.store, "unbound", false).await;
    fixture.install("unbound", "active", CREATED);
    fixture
        .state
        .sessions
        .lock()
        .unwrap()
        .get_mut("unbound")
        .unwrap()
        .runtime
        .bind_workspace_lease(None);
    assert_unavailable(request(router(&fixture, true), Some(TOKEN), None).await);
    fixture.state.sessions.lock().unwrap().remove("unbound");

    let (status, body) = request(router(&fixture, true), Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["rows"],
        serde_json::json!([])
    );

    fixture.store.close().await.unwrap();
    assert_unavailable(request(router(&fixture, true), Some(TOKEN), None).await);
}

#[tokio::test]
async fn live_uses_renderer_access_checks_and_rejects_an_over_budget_capture() {
    let fixture = Fixture::open().await;
    for index in 0..=crate::session_store::LIVE_RESPONSE_MAX_ROWS {
        fixture.install(&format!("live-{index}"), "creating", CREATED);
    }
    let router = router(&fixture, true);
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
    fixture.store.close().await.unwrap();
}

struct Fixture {
    root: tempfile::TempDir,
    state: Arc<AppState>,
    store: Arc<SessionStore>,
    owner: Arc<SessionWrites>,
}

impl Fixture {
    async fn open() -> Self {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let (metadata_root, workspace) = {
            let mut guard = state.workspace.lock().unwrap();
            let workspace = guard.as_mut().unwrap();
            let metadata_root = workspace.metadata.root_path();
            workspace.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&metadata_root).unwrap(),
            ));
            (metadata_root, workspace.path.to_string_lossy().into_owned())
        };
        let store = Arc::new(
            SessionStore::initialize(metadata_root, workspace)
                .await
                .unwrap(),
        );
        let owner = SessionWrites::bind(state.clone(), store.clone()).unwrap();
        Self {
            root,
            state,
            store,
            owner,
        }
    }

    fn install(&self, id: &str, phase: &str, created_at: &str) {
        let (status, lifecycle) = match phase {
            "creating" => ("creating", "creating"),
            "active" => ("running", "alive"),
            "ending" => ("running", "stopping"),
            "ended" => ("ended", "dead"),
            _ => panic!("unexpected fixture lifecycle phase: {phase}"),
        };
        let mut info = crate::test_support::test_session_info(
            id,
            id,
            self.root.path().to_string_lossy().into_owned(),
            status,
            created_at,
        );
        info.lifecycle_phase = phase.into();
        info.lifecycle = lifecycle.into();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let workspace = self.state.workspace.lock().unwrap();
        let mut runtime = crate::runtime::session_runtime::SessionRuntime::detached_test();
        runtime.bind_workspace_lease(workspace.as_ref().unwrap().lease.as_ref());
        self.state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info,
                active_work_hook: false,
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
    }
}

async fn assert_request_waiting(mut request: Pin<&mut impl Future>) {
    std::future::poll_fn(|cx| {
        assert!(request.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}

fn assert_unavailable((status, body): (StatusCode, Bytes)) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        serde_json::json!({ "reasonCode": "live_sessions_unavailable" })
    );
}

#[tokio::test]
async fn live_rejects_same_path_workspace_replacement_during_sql_read() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "running", false).await;
    fixture.install("running", "active", CREATED);
    let route = router(&fixture, true);
    let pause = crate::session_store::test_worker::pause(&fixture.store);
    let mut response = Box::pin(request(route, Some(TOKEN), None));
    assert_request_waiting(response.as_mut()).await;
    assert!(crate::session_store::test_worker::live_read_is_queued(
        &fixture.store,
        "running"
    ));
    {
        let mut guard = fixture.state.workspace.lock().unwrap();
        let workspace = guard.as_mut().unwrap();
        workspace.metadata = crate::metadata::MetadataStore::new(&workspace.metadata.root_path());
    }
    drop(pause);
    assert_unavailable(response.await);
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn live_rejects_replaced_runtime_with_same_creation_during_sql_read() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "running", false).await;
    fixture.install("running", "active", CREATED);
    let route = router(&fixture, true);
    let pause = crate::session_store::test_worker::pause(&fixture.store);
    let mut response = Box::pin(request(route, Some(TOKEN), None));
    assert_request_waiting(response.as_mut()).await;
    assert!(crate::session_store::test_worker::live_read_is_queued(
        &fixture.store,
        "running"
    ));
    fixture.install("running", "active", CREATED);
    drop(pause);
    assert_unavailable(response.await);
    fixture.store.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_returns_unavailable_when_the_workspace_owner_is_busy() {
    let fixture = Fixture::open().await;
    let route = router(&fixture, true);
    let state = fixture.state.clone();
    let (locked, acquired) = tokio::sync::oneshot::channel();
    let (release, waiting) = tokio::sync::oneshot::channel();
    let holder = tokio::task::spawn_blocking(move || {
        let _workspace = state.workspace.lock().unwrap();
        locked.send(()).unwrap();
        let _ = waiting.blocking_recv();
    });
    acquired.await.unwrap();

    let pending = tokio::spawn(request(route, Some(TOKEN), None));
    let response = tokio::time::timeout(std::time::Duration::from_secs(2), pending).await;
    release.send(()).unwrap();
    holder.await.unwrap();
    assert_unavailable(
        response
            .expect("live read waited on the workspace lock")
            .unwrap(),
    );
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn live_owner_rechecks_the_same_runtimes_phase_after_encoding() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "running", false).await;
    fixture.install("running", "active", CREATED);

    let result = fixture
        .owner
        .encode_live([], |rows, captured, _| {
            assert_eq!(rows.len(), 1);
            assert!(matches!(
                captured[0].phase,
                crate::session_application::sql_writes::live_read::LivePhase::Active
            ));
            {
                let _workspace = fixture.state.workspace.try_lock().unwrap();
                let mut handles = fixture.state.sessions.try_lock().unwrap();
                crate::runtime::observed_status::mark_handle_ending(
                    handles.get_mut("running").unwrap(),
                    "2026-01-02T00:00:00Z".into(),
                );
            }
            Ok(serde_json::to_vec(&rows)?)
        })
        .await;
    assert!(matches!(
        result,
        Err(crate::session_store::StoreError::Conflict)
    ));
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn live_rejects_a_new_runtime_registered_during_sql_read() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "running", false).await;
    fixture.install("running", "active", CREATED);
    insert(&fixture.store, "new-runtime", false).await;
    let route = router(&fixture, true);
    let pause = crate::session_store::test_worker::pause(&fixture.store);
    let mut response = Box::pin(request(route, Some(TOKEN), None));
    assert_request_waiting(response.as_mut()).await;
    assert!(crate::session_store::test_worker::live_read_is_queued(
        &fixture.store,
        "running"
    ));
    fixture.install("new-runtime", "active", CREATED);
    drop(pause);
    assert_unavailable(response.await);
    fixture.store.close().await.unwrap();
}

async fn next_update(updates: &mut SessionUpdateSource) -> Value {
    let body = updates.next().await.unwrap().expect("an update");
    serde_json::from_slice(body.as_ref()).unwrap()
}

#[tokio::test]
async fn staged_updates_split_live_changes_from_history_and_reset_on_reconnect() {
    use crate::session_store::{HistoryQuery, StoreError};
    use serde_json::json;

    let fixture = Fixture::open().await;
    insert(&fixture.store, "live", false).await;
    fixture.install("live", "active", CREATED);
    insert(&fixture.store, "closed-first", true).await;
    insert(&fixture.store, "closed-second", true).await;
    let page = fixture
        .store
        .history(HistoryQuery {
            limit: Some(1),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut updates = SessionUpdateSource::new(fixture.owner.clone());
    let initial = next_update(&mut updates).await;
    assert_eq!(initial["reset"], true);
    assert_eq!(initial["changed"].as_array().unwrap().len(), 1);
    assert_eq!(initial["changed"][0]["id"], "live");
    assert_eq!(initial["history_changed"], page.generation.to_string());
    assert!(updates.next().await.unwrap().is_none());

    fixture
        .store
        .patch(
            "live".into(),
            json!({
                "metadataRevision": initial["changed"][0]["revision"],
                "patch": { "agentMetadata": { "summary": "New live summary" } }
            }),
        )
        .await
        .unwrap();
    let live = next_update(&mut updates).await;
    assert_eq!(live["reset"], false);
    assert_eq!(live["changed"][0]["summary"], "New live summary");
    assert_eq!(live["changed"][0]["createdAt"], CREATED);
    assert_eq!(live["removed"], json!([]));
    assert!(!live.as_object().unwrap().contains_key("history_changed"));

    let continuation = HistoryQuery {
        cursor: page.cursor,
        limit: Some(1),
        ..Default::default()
    };
    assert!(fixture.store.history(continuation.clone()).await.is_ok());
    insert(&fixture.store, "closed-third", true).await;
    insert(&fixture.store, "closed-fourth", true).await;
    let history = next_update(&mut updates).await;
    assert_eq!(history["reset"], false);
    assert_eq!(history["changed"], json!([]));
    assert_eq!(history["removed"], json!([]));
    assert!(matches!(
        fixture.store.history(continuation).await,
        Err(StoreError::Conflict)
    ));
    let latest = fixture
        .store
        .history(HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(history["history_changed"], latest.generation.to_string());
    assert!(updates.next().await.unwrap().is_none());

    let mut reconnected = SessionUpdateSource::new(fixture.owner.clone());
    let fresh = next_update(&mut reconnected).await;
    assert_eq!(fresh["reset"], true);
    assert_eq!(fresh["changed"][0]["summary"], "New live summary");
    assert_eq!(fresh["history_changed"], latest.generation.to_string());
    assert_eq!(fresh["changed"].as_array().unwrap().len(), 1);
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn staged_updates_remove_a_finalized_runtime_and_invalidate_history() {
    use crate::session_application::sql_writes::lifecycle::LifecycleWrite;
    use crate::session_store::HistoryQuery;
    use serde_json::json;

    let fixture = Fixture::open().await;
    insert(&fixture.store, "finished", false).await;
    fixture.install("finished", "active", CREATED);
    let runtime = fixture.state.sessions.lock().unwrap()["finished"]
        .runtime
        .identity();
    let mut updates = SessionUpdateSource::new(fixture.owner.clone());
    let initial = next_update(&mut updates).await;
    fixture
        .owner
        .lifecycle(
            "finished".into(),
            runtime.clone(),
            LifecycleWrite::Transition {
                status: "ended".into(),
            },
        )
        .await
        .unwrap();
    let ending = next_update(&mut updates).await;
    assert_eq!(ending["changed"][0]["lifecyclePhase"], "ending");
    assert_eq!(ending["removed"], json!([]));
    assert!(!ending.as_object().unwrap().contains_key("history_changed"));

    fixture
        .owner
        .lifecycle(
            "finished".into(),
            runtime,
            LifecycleWrite::Finalize {
                snapshot: crate::metadata::ObservedStatusSnapshotMetadata {
                    value: None,
                    source: "peon".into(),
                    confidence: None,
                    observed_at: None,
                    attention_origin: None,
                },
                fallback_status: "ended".into(),
            },
        )
        .await
        .unwrap();
    let finalized = next_update(&mut updates).await;
    assert_eq!(finalized["changed"], json!([]));
    assert_eq!(finalized["removed"], json!(["finished"]));
    assert_ne!(finalized["history_changed"], initial["history_changed"]);
    let page = fixture
        .store
        .history(HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(page.rows[0].id, "finished");
    assert_eq!(finalized["history_changed"], page.generation.to_string());
    assert_eq!(
        fixture.state.sessions.lock().unwrap()["finished"]
            .info
            .lifecycle_phase,
        "ended"
    );
    assert!(updates.next().await.unwrap().is_none());
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn staged_updates_discard_a_read_from_a_replaced_workspace() {
    use crate::session_store::StoreError;

    let fixture = Fixture::open().await;
    insert(&fixture.store, "live", false).await;
    fixture.install("live", "active", CREATED);
    let mut updates = SessionUpdateSource::new(fixture.owner.clone());
    let initial = next_update(&mut updates).await;
    let pause = crate::session_store::test_worker::pause(&fixture.store);
    let mut pending = Box::pin(updates.next());
    assert_request_waiting(pending.as_mut()).await;
    assert!(crate::session_store::test_worker::live_read_is_queued(
        &fixture.store,
        "live"
    ));
    {
        let mut workspace = fixture.state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        ws.metadata = crate::metadata::MetadataStore::new(&ws.metadata.root_path());
    }
    drop(pause);
    assert!(matches!(pending.await, Err(StoreError::Conflict)));

    let owner = SessionWrites::bind(fixture.state.clone(), fixture.store.clone()).unwrap();
    let mut reconnected = SessionUpdateSource::new(owner);
    let fresh = next_update(&mut reconnected).await;
    assert_eq!(fresh["changed"], initial["changed"]);
    assert_eq!(fresh["history_changed"], initial["history_changed"]);
    assert_eq!(fresh["reset"], true);
    assert_ne!(fresh["instance"], initial["instance"]);
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn staged_updates_keep_all_removals_when_the_live_set_becomes_empty() {
    use serde_json::json;
    let fixture = Fixture::open().await;
    let ids: Vec<String> = (0..72)
        .map(|i| format!("{}-{i:03}", "x".repeat(250)))
        .collect();
    for id in &ids {
        insert(&fixture.store, id, false).await;
        fixture.install(id, "active", CREATED);
    }
    let mut updates = SessionUpdateSource::new(fixture.owner.clone());
    assert_eq!(
        next_update(&mut updates).await["changed"]
            .as_array()
            .unwrap()
            .len(),
        ids.len()
    );
    fixture.state.sessions.lock().unwrap().clear();

    let removed = updates.next().await.unwrap().unwrap();
    assert!(removed.as_ref().len() > crate::session_store::live_response_byte_bound(0));
    let value: Value = serde_json::from_slice(removed.as_ref()).unwrap();
    assert_eq!(value["changed"], json!([]));
    assert_eq!(value["removed"], json!(ids));
    assert!(!value.as_object().unwrap().contains_key("history_changed"));
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn staged_updates_do_not_reserve_removals_for_ids_still_present() {
    use crate::session_store::StoreError;

    let fixture = Fixture::open().await;
    for i in 0..72 {
        let id = format!("{}-{i:03}", "x".repeat(250));
        insert(&fixture.store, &id, false).await;
        fixture.install(&id, "active", CREATED);
    }
    let mut updates = SessionUpdateSource::new(fixture.owner.clone());
    assert_eq!(
        next_update(&mut updates).await["changed"]
            .as_array()
            .unwrap()
            .len(),
        72
    );

    // Short additional IDs bring the command close to the queue's byte limit.
    // Every original ID still exists. The first short ID has no SQLite row
    // and must fail at the indexed read, after admission.
    for i in 0..(2044 - 72) {
        fixture.install(&format!("{i:04x}"), "creating", CREATED);
    }
    let error = updates
        .next()
        .await
        .err()
        .expect("the missing row fails the read");
    assert!(matches!(error, StoreError::Missing), "{error:?}");
    fixture.store.close().await.unwrap();
}

#[path = "session_live_socket_tests.rs"]
mod socket;

#[tokio::test(flavor = "multi_thread")]
async fn a_live_read_waits_for_a_lock_another_request_holds() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "live", false).await;
    fixture.install("live", "active", CREATED);
    let (held, is_held) = std::sync::mpsc::channel();
    let state = fixture.state.clone();
    let other = std::thread::spawn(move || {
        let _workspace = state.workspace.lock().unwrap();
        held.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
    });
    is_held.recv().unwrap();

    let (status, _) = request(router(&fixture, true), Some(TOKEN), None).await;

    assert_eq!(status, StatusCode::OK);
    other.join().unwrap();
}
