//! The production router over workspaces opened through the real switch.
use crate::http::session_handlers::{set_workspace_as, WorkspaceRequest};
use crate::http::session_read_protocol::{
    ClientSessionReadCapability as Capability, SESSION_READ_PROTOCOL_HEADER,
};
use crate::session_application::sql_writes::activated::tests::{
    activated, app, current_path, current_store, Workspace,
};
use crate::AppState;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};
use tokio_tungstenite::{connect_async, tungstenite::Error as WsError};
use tower::ServiceExt;

struct App {
    _serial: crate::runtime::peon_runtime::DiagnosticTestGuard,
    home: tempfile::TempDir,
    json: tempfile::TempDir,
    state: Arc<AppState>,
}

impl App {
    /// Starts in a JSON workspace.
    fn new() -> Self {
        let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
        let (json, state) = app();
        Self {
            _serial,
            home: tempfile::tempdir().unwrap(),
            json,
            state,
        }
    }

    async fn in_sql(sessions: &[(&str, &str)]) -> (Self, Workspace) {
        let app = Self::new();
        let ws = activated(app.home.path(), sessions);
        assert_eq!(app.open(&ws.path, Capability::V2Only).await.0, 200);
        (app, ws)
    }

    async fn open(&self, path: &Path, capability: Capability) -> (u16, Value) {
        let identity = std::fs::canonicalize(path).unwrap();
        let home = self.home.path().to_path_buf();
        let path = path.to_string_lossy().into_owned();
        let (state, workspace_identity) = (self.state.clone(), identity.display().to_string());
        // The layer is what tells open streams that the workspace changed.
        let router = Router::new()
            .route(
                "/workspace",
                post(move || async move {
                    let request = WorkspaceRequest {
                        path,
                        workspace_identity,
                    };
                    set_workspace_as(state, request, capability, &home).await
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                self.state.clone(),
                crate::workspace_updates::invalidate_mutations,
            ));
        let request = Request::post("/workspace").body(Body::empty()).unwrap();
        read(router.oneshot(request).await.unwrap()).await
    }

    async fn get(&self, uri: &str, protocol: Option<&str>) -> (u16, Value) {
        let mut request = Request::get(uri);
        if let Some(protocol) = protocol {
            request = request.header(SESSION_READ_PROTOCOL_HEADER, protocol);
        }
        self.send(request.body(Body::empty()).unwrap()).await
    }

    async fn send(&self, request: Request<Body>) -> (u16, Value) {
        let router = crate::build_router(self.state.clone());
        read(router.oneshot(request).await.unwrap()).await
    }

    async fn act(&self, id: &str, action: &str, token: &Value) -> (u16, Value) {
        let body = json!({ "action": action, "token": token }).to_string();
        let request = Request::post(format!("/sessions/{id}/state"))
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        self.send(request).await
    }
}

async fn read(response: axum::response::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::String(text)),
    )
}

fn ids(page: &Value) -> Vec<&str> {
    let rows = page.get("rows").unwrap_or(page).as_array().unwrap();
    rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
}

const PAGED: [&str; 3] = ["/sessions/live", "/sessions/history", "/sessions/done"];

#[tokio::test(flavor = "multi_thread")]
async fn each_workspace_answers_its_own_protocol_across_switches() {
    let app = App::new();
    let ws = activated(app.home.path(), &[("done", "ended"), ("live", "ended")]);
    let in_json = |app: &App| assert_ne!(current_path(&app.state), ws.path);
    let refused = json!({
        "reasonCode": "session_read_protocol_mismatch",
        "storageFormat": 1,
        "supportedProtocols": [1],
    });

    in_json(&app);
    for protocol in [None, Some("1"), Some("1,2")] {
        assert_eq!(app.get("/sessions", protocol).await, (200, json!([])));
    }
    assert_eq!(
        app.get("/sessions", Some("2")).await,
        (409, refused.clone())
    );
    for uri in PAGED {
        assert_eq!(app.get(uri, Some("2")).await, (409, refused.clone()));
    }
    let storage = json!({ "sessionReadProtocol": 1 });
    assert_eq!(app.get("/workspace/storage", None).await, (200, storage));

    // A client that cannot read pages must not end up in such a workspace.
    let (status, message) = app.open(&ws.path, Capability::LegacyOnly).await;
    assert_eq!(status, 500);
    assert!(message.as_str().unwrap().contains("compatible OrkWorks"));
    in_json(&app);

    let (status, opened) = app.open(&ws.path, Capability::V1AndV2).await;
    assert_eq!((status, &opened["sessionReadProtocol"]), (200, &json!(2)));
    for uri in [&["/sessions"], &PAGED[..]].concat() {
        let (status, body) = app.get(uri, None).await;
        assert_eq!(status, 426, "{uri}");
        assert_eq!(body["requiredProtocol"], 2);
        assert_eq!(app.get(uri, Some("two")).await.0, 400, "{uri}");
    }
    // Ended sessions are on the pages only.
    assert_eq!(app.get("/sessions", Some("2")).await, (200, json!([])));
    let (_, history) = app.get("/sessions/history", Some("2")).await;
    assert_eq!(ids(&history), ["live", "done"]);
    assert_eq!(ids(&app.get("/sessions/live", Some("2")).await.1).len(), 0);
    let (_, detail) = app.get("/sessions/%6Cive", Some("2")).await;
    assert_eq!(detail["document"]["id"], "live");
    assert_eq!(app.get("/sessions/gone", Some("2")).await.0, 404);

    let (status, opened) = app.open(app.json.path(), Capability::V1AndV2).await;
    assert_eq!((status, &opened["sessionReadProtocol"]), (200, &json!(1)));
    assert_eq!(app.get("/sessions", None).await, (200, json!([])));
    assert_eq!(app.get(PAGED[1], Some("2")).await, (409, refused));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_leads_to_every_action_on_an_ended_session() {
    let (app, _ws) = App::in_sql(&[("done", "ended")]).await;
    let detail = || app.get("/sessions/done", Some("2"));

    let (_, first) = detail().await;
    assert_eq!(first["organization"]["state"], "closed");
    assert_eq!(first["actions"]["sessionState"], "closed");
    assert_eq!(first["actions"]["favorited"], false);
    let token = &first["actions"]["sessionActionToken"];
    assert_eq!(app.act("done", "archive", token).await.0, 200);
    // The same token names a state that has passed.
    assert_eq!(app.act("done", "delete", token).await.0, 409);
    let (_, closed) = app.get("/sessions/history?state=closed", Some("2")).await;
    assert_eq!(ids(&closed).len(), 0);

    for (state, action) in [("archived", "restore"), ("closed", "delete")] {
        let (_, now) = detail().await;
        assert_eq!(now["organization"]["state"], state);
        let token = &now["actions"]["sessionActionToken"];
        assert_eq!(app.act("done", action, token).await.0, 200, "{action}");
    }
    assert_eq!(detail().await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_past_session_can_be_listed_like_a_running_one() {
    let (app, _ws) = App::in_sql(&[("done", "ended"), ("other", "ended")]).await;
    let selected = |id: &str| {
        let uri = format!("/sessions?selected={id}");
        let app = &app;
        async move { app.get(&uri, Some("1,2")).await }
    };

    let (status, rows) = selected("done").await;
    assert_eq!((status, ids(&rows)), (200, vec!["done"]));
    let row = &rows[0];
    assert_eq!(row["lifecycle"], "dead");
    assert_eq!(row["sessionState"], "closed");
    // Its token is good for the same actions as the one in the details.
    let (_, detail) = app.get("/sessions/done", Some("2")).await;
    let token = &row["sessionActionToken"];
    assert_eq!(token, &detail["actions"]["sessionActionToken"]);
    assert_eq!(app.act("done", "archive", token).await.0, 200);

    let (_, rows) = selected("done").await;
    assert_eq!(rows[0]["sessionState"], "archived");
    let token = &rows[0]["sessionActionToken"];
    assert_eq!(app.act("done", "delete", token).await.0, 200);
    for gone in ["done", "never", "..%2Fdone"] {
        assert_eq!(selected(gone).await, (200, json!([])), "{gone}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_store_is_an_error_and_never_an_empty_page() {
    let (app, _ws) = App::in_sql(&[("done", "ended")]).await;
    current_store(&app.state).close().await.unwrap();
    for uri in PAGED {
        let (status, body) = app.get(uri, Some("2")).await;
        assert_eq!(status, 503, "{uri}");
        assert!(body["reasonCode"].as_str().is_some(), "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn both_streams_serve_a_switched_workspace_and_end_when_it_is_left() {
    let (app, ws) = App::in_sql(&[("done", "ended")]).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = crate::build_router(app.state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let connect = |workspace: &Path, more: &str| {
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &workspace.to_string_lossy());
        connect_async(format!("{url}{more}"))
    };
    let refusal = |result| match result {
        Err(WsError::Http(response)) => {
            let response: tokio_tungstenite::tungstenite::http::Response<_> = response;
            response.status().as_u16()
        }
        _ => panic!("expected a refusal"),
    };
    const SUMMARIES: &str = "&sessionReadProtocol=2";
    const ROWS: &str = "&sessionReadProtocol=2&capability=status-enrichment-v1";

    let old = "&capability=status-enrichment-v1";
    assert_eq!(refusal(connect(&ws.path, old).await.map(drop)), 426);
    let (mut summaries, _) = connect(&ws.path, SUMMARIES).await.unwrap();
    let (mut rows, _) = connect(&ws.path, ROWS).await.unwrap();
    let frame = summaries.next().await.unwrap().unwrap();
    let frame: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(
        (&frame["version"], &frame["reset"]),
        (&json!(2), &json!(true))
    );
    let frame = rows.next().await.unwrap().unwrap();
    let frame: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(frame["sessions"], json!([]), "{frame}");

    let json = std::fs::canonicalize(app.json.path()).unwrap();
    assert_eq!(app.open(&json, Capability::V2Only).await.0, 200);
    for (name, socket) in [("summaries", &mut summaries), ("rows", &mut rows)] {
        let ended = async {
            while let Some(Ok(message)) = socket.next().await {
                if message.is_close() {
                    break;
                }
            }
        };
        let limit = Duration::from_secs(15);
        let ended = tokio::time::timeout(limit, ended).await;
        assert!(ended.is_ok(), "{name} stream stays open");
    }
    for paged in [SUMMARIES, ROWS] {
        assert_eq!(refusal(connect(&json, paged).await.map(drop)), 409);
    }
    connect(&json, old).await.unwrap();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_notices_name_old_files_that_changed_after_the_switch() {
    let app = App::new();
    let ws = activated(app.home.path(), &[("done", "ended"), ("kept", "ended")]);
    std::fs::write(ws.root.join("sessions/done.json"), "{}").unwrap();
    std::fs::remove_file(ws.root.join("sessions/kept.json")).unwrap();
    assert_eq!(app.open(&ws.path, Capability::V2Only).await.0, 200);

    let mut last = Value::Null;
    for _ in 0..500 {
        let (status, body) = app.get("/workspace/storage", None).await;
        assert_eq!(status, StatusCode::OK.as_u16());
        last = body["opening"].clone();
        if last["cleanup"]["status"] != "pending" && last["legacyFiles"]["status"] != "pending" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        last,
        json!({
            "legacyFiles": {
                "status": "checked",
                "changed": 1,
                "missing": 1,
                "examples": ["sessions/done.json", "sessions/kept.json"],
            },
            "cleanup": { "status": "finished", "pendingDeletions": 0 },
            "keptWorktrees": [],
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_read_across_a_switch_is_negotiated_again() {
    let app = App::new();
    let ws = activated(app.home.path(), &[("done", "ended")]);
    let headers = axum::http::HeaderMap::new();
    let reads = std::sync::atomic::AtomicUsize::new(0);

    let (status, _) = read(
        super::negotiated(&app.state, &headers, || async {
            reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(app.open(&ws.path, Capability::V2Only).await.0, 200);
            axum::Json(json!([])).into_response()
        })
        .await,
    )
    .await;

    // The short list of the new workspace must not reach a client that cannot tell.
    assert_eq!(status, 426);
    assert_eq!(reads.into_inner(), 1);
}
