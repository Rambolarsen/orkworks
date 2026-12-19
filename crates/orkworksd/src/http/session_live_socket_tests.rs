use super::{insert, Fixture, CREATED, TOKEN};
use crate::http::{
    api_auth::{require_api_access, ApiAccess, WEBSOCKET_PROTOCOL},
    session_live_handlers::{subscribe_v2, SessionSocket},
};
use axum::{
    http::{header, StatusCode},
    middleware,
    routing::get,
    Extension, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{net::SocketAddr, time::Duration};
use tokio::{net::TcpStream, task::JoinHandle};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Error, Message},
    MaybeTlsStream, WebSocketStream,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve(fixture: &Fixture) -> (JoinHandle<()>, SocketAddr) {
    let app = Router::new()
        .route("/workspace/updates", get(subscribe_v2))
        .layer(Extension(SessionSocket::new(fixture.owner.clone())))
        .layer(middleware::from_fn_with_state(
            ApiAccess::enforced(TOKEN.into()),
            require_api_access,
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    (
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }),
        address,
    )
}

async fn connect(
    address: SocketAddr,
    workspace: &str,
    version: Option<&str>,
    token: Option<&str>,
    origin: &str,
) -> Result<Socket, Error> {
    let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
    url.query_pairs_mut().append_pair("workspace", workspace);
    if let Some(version) = version {
        url.query_pairs_mut()
            .append_pair("sessionReadProtocol", version);
    }
    let mut request = url.as_str().into_client_request().unwrap();
    let protocols = match token {
        Some(token) => format!("{WEBSOCKET_PROTOCOL}, orkworks.token.{token}"),
        None => WEBSOCKET_PROTOCOL.into(),
    };
    request
        .headers_mut()
        .insert(header::SEC_WEBSOCKET_PROTOCOL, protocols.parse().unwrap());
    request
        .headers_mut()
        .insert(header::ORIGIN, origin.parse().unwrap());
    let (socket, response) = connect_async(request).await?;
    assert_eq!(
        response.headers()[header::SEC_WEBSOCKET_PROTOCOL],
        WEBSOCKET_PROTOCOL
    );
    Ok(socket)
}

async fn next(socket: &mut Socket) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(8), socket.next())
        .await
        .expect("update frame deadline")
        .expect("socket stays open")
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

fn assert_reset(frame: &Value, title: &str) {
    assert_eq!(frame["version"], 2);
    assert_eq!(frame["sequence"], 0);
    assert!(frame.get("base").is_none());
    assert_eq!(frame["reset"], true);
    assert_eq!(frame["changed"].as_array().unwrap().len(), 1);
    assert_eq!(frame["changed"][0]["id"], "live");
    assert_eq!(frame["changed"][0]["summary"], title);
    assert_eq!(frame["removed"], json!([]));
    assert!(frame["history_changed"].as_str().is_some());
}

#[tokio::test]
async fn version_two_socket_recovers_after_a_missed_update_and_reconnects() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "live", false).await;
    fixture.install("live", "active", CREATED);
    insert(&fixture.store, "closed", true).await;
    let (server, address) = serve(&fixture).await;
    let workspace = fixture.store.location().1;
    let mut socket = connect(address, workspace, Some("2"), Some(TOKEN), "file://")
        .await
        .unwrap();

    let snapshot = next(&mut socket).await;
    assert_reset(&snapshot, &"\u{1}".repeat(320));
    fixture
        .store
        .patch(
            "live".into(),
            json!({
                "metadataRevision": snapshot["changed"][0]["revision"],
                "patch": {"agentMetadata":{"summary":"Updated live summary"}}
            }),
        )
        .await
        .unwrap();
    let missed = next(&mut socket).await;
    assert_eq!(missed["version"], 2);
    assert_eq!(missed["instance"], snapshot["instance"]);
    assert_eq!(missed["base"], snapshot["sequence"]);
    assert_eq!(missed["sequence"], 1);
    assert_eq!(missed["changed"][0]["summary"], "Updated live summary");
    assert!(missed.get("history_changed").is_none());

    insert(&fixture.store, "closed-after-gap", true).await;
    let gap = next(&mut socket).await;
    assert_eq!(gap["instance"], snapshot["instance"]);
    assert_eq!(gap["base"], missed["sequence"]);
    assert_eq!(gap["sequence"], 2);
    assert_ne!(gap["base"], snapshot["sequence"]);
    assert_eq!(gap["changed"], json!([]));
    assert_ne!(gap["history_changed"], snapshot["history_changed"]);

    socket.send(Message::Text("refresh".into())).await.unwrap();
    let reset = next(&mut socket).await;
    assert_reset(&reset, "Updated live summary");
    assert_ne!(reset["instance"], snapshot["instance"]);
    assert_eq!(reset["history_changed"], gap["history_changed"]);
    socket.close(None).await.unwrap();

    let mut reconnected = connect(address, workspace, Some("2"), Some(TOKEN), "file://")
        .await
        .unwrap();
    let fresh = next(&mut reconnected).await;
    assert_reset(&fresh, "Updated live summary");
    assert_ne!(fresh["instance"], reset["instance"]);
    assert_eq!(fresh["history_changed"], reset["history_changed"]);
    reconnected.close(None).await.unwrap();
    server.abort();
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn version_two_socket_requires_renderer_access_workspace_and_version() {
    let fixture = Fixture::open().await;
    let (server, address) = serve(&fixture).await;
    let workspace = fixture.store.location().1;
    for (path, version, token, origin, status) in [
        (
            workspace,
            Some("2"),
            None,
            "file://",
            StatusCode::UNAUTHORIZED,
        ),
        (
            workspace,
            Some("2"),
            Some(TOKEN),
            "https://example.invalid",
            StatusCode::FORBIDDEN,
        ),
        (
            workspace,
            None,
            Some(TOKEN),
            "file://",
            StatusCode::UPGRADE_REQUIRED,
        ),
        (
            workspace,
            Some("1"),
            Some(TOKEN),
            "file://",
            StatusCode::UPGRADE_REQUIRED,
        ),
        (
            "/other-workspace",
            Some("2"),
            Some(TOKEN),
            "file://",
            StatusCode::CONFLICT,
        ),
    ] {
        let Err(Error::Http(response)) = connect(address, path, version, token, origin).await
        else {
            panic!("expected a rejected WebSocket handshake");
        };
        assert_eq!(response.status(), status);
        if status == StatusCode::UPGRADE_REQUIRED {
            assert_eq!(
                response
                    .headers()
                    .get(header::UPGRADE)
                    .and_then(|value| value.to_str().ok()),
                Some(crate::http::session_read_protocol::UPGRADE_HEADER_VALUE)
            );
            let body: Value =
                serde_json::from_slice(response.body().as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(
                body,
                json!({
                    "reasonCode": crate::http::session_read_protocol::UPGRADE_REQUIRED_REASON_CODE,
                    "requiredProtocol": 2,
                    "supportedProtocols": [2],
                })
            );
        }
    }
    server.abort();
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn version_two_socket_discards_updates_after_same_path_workspace_replacement() {
    let fixture = Fixture::open().await;
    insert(&fixture.store, "live", false).await;
    fixture.install("live", "active", CREATED);
    let (server, address) = serve(&fixture).await;
    let mut socket = connect(
        address,
        fixture.store.location().1,
        Some("2"),
        Some(TOKEN),
        "file://",
    )
    .await
    .unwrap();
    assert_eq!(next(&mut socket).await["changed"][0]["id"], "live");
    {
        let mut workspace = fixture.state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        ws.metadata = crate::metadata::MetadataStore::new(&ws.metadata.root_path());
    }

    let unavailable = next(&mut socket).await;
    assert_eq!(unavailable, json!({"type":"unavailable", "version":2}));
    let next = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap();
    assert!(matches!(next, Some(Ok(Message::Close(_)))));
    server.abort();
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn version_two_socket_limits_retained_buffers_and_admits_replacements() {
    let fixture = Fixture::open().await;
    let (server, address) = serve(&fixture).await;
    let workspace = fixture.store.location().1;
    let open = || connect(address, workspace, Some("2"), Some(TOKEN), "file://");
    let mut first = open().await.unwrap();
    let mut second = open().await.unwrap();
    assert_eq!(next(&mut first).await["reset"], true);
    assert_eq!(next(&mut second).await["reset"], true);
    let Err(Error::Http(response)) = open().await else {
        panic!("a third socket exceeded the connection budget");
    };
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    first.close(None).await.unwrap();
    let mut replacement = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match open().await {
                Ok(socket) => break socket,
                Err(Error::Http(response))
                    if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("unexpected connection error: {error}"),
            }
        }
    })
    .await
    .expect("the closed socket releases its connection slot");
    assert_eq!(next(&mut replacement).await["reset"], true);
    second.close(None).await.unwrap();
    replacement.close(None).await.unwrap();
    server.abort();
    fixture.store.close().await.unwrap();
}

#[tokio::test]
async fn version_two_socket_closes_after_a_claimed_read_stalls() {
    let fixture = Fixture::open().await;
    let (server, address) = serve(&fixture).await;
    let mut stalled = crate::session_store::test_worker::hold_next_live_read(&fixture.store);
    let mut socket = connect(
        address,
        fixture.store.location().1,
        Some("2"),
        Some(TOKEN),
        "file://",
    )
    .await
    .unwrap();
    stalled.entered().await;

    assert_eq!(
        next(&mut socket).await,
        json!({"type":"unavailable", "version":2})
    );
    let next = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap();
    assert!(matches!(next, Some(Ok(Message::Close(_)))));
    drop(stalled);
    server.abort();
    fixture.store.close().await.unwrap();
}
