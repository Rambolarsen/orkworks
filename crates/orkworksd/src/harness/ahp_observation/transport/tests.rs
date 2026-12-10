use super::*;
use crate::harness::ahp_observation::{Attention, Scope, DEADLINE_MS, MAX_FRAME};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{io::duplex, time::Instant};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        handshake::server::{Request, Response},
        http::StatusCode,
        protocol::{
            frame::{
                coding::{Data, OpCode},
                Frame,
            },
            Message,
        },
    },
    WebSocketStream,
};

const URI: &str = "ahp-session:/one";
const DIR: &str = "file:///C:/fixture/a";
const TOKEN_QUERY: &str = "tkn=synthetic-ahp-fixture";
const PIPE: usize = 4096;

type Peer = WebSocketStream<DuplexStream>;

fn observer() -> Observer {
    Observer::new(Scope::new("fixture-host", "fixture-workspace", &[DIR]).unwrap())
}

// Tungstenite fixes the callback error type to a full HTTP response.
#[allow(clippy::result_large_err)]
async fn accept(stream: DuplexStream) -> Peer {
    accept_hdr_async(stream, |req: &Request, res: Response| {
        assert_eq!(req.uri().path(), "/");
        assert_eq!(req.uri().query(), Some(TOKEN_QUERY));
        Ok(res)
    })
    .await
    .unwrap()
}

async fn read_json(peer: &mut Peer) -> Value {
    let msg = peer.next().await.unwrap().unwrap();
    let Message::Text(text) = msg else {
        panic!("expected generated text message")
    };
    serde_json::from_str(&text).unwrap()
}

async fn send_json(peer: &mut Peer, value: Value) {
    peer.send(Message::Text(value.to_string())).await.unwrap();
}

fn reply(req: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id": req["id"], "result":result})
}

async fn initialize(peer: &mut Peer, version: &str) {
    let req = read_json(peer).await;
    assert_eq!(
        req,
        json!({"jsonrpc":"2.0","id":req["id"],"method":"initialize",
        "params":{"channel":"ahp-root://","protocolVersions":["1.1.0"],
        "clientId":"synthetic-read-only-observer","initialSubscriptions":["ahp-root://"]}})
    );
    send_json(peer, reply(&req, json!({"protocolVersion":version}))).await;
}

async fn list_request(peer: &mut Peer) -> Value {
    let req = read_json(peer).await;
    assert_eq!(
        req,
        json!({"jsonrpc":"2.0","id":req["id"],"method":"listSessions",
        "params":{"channel":"ahp-root://"}})
    );
    req
}

fn row(status: u32) -> Value {
    json!({"resource":URI,"provider":"copilot","status":status,"workingDirectories":[DIR]})
}

fn attention<'a>(t: &'a FixtureTransport<'_>) -> Option<&'a Attention> {
    t.view()?.2.get(URI)
}

async fn normal_fixture(peer: &mut Peer, rows: Vec<Value>) {
    initialize(peer, "1.1.0").await;
    let req = list_request(peer).await;
    send_json(peer, reply(&req, json!({"items":rows}))).await;
}

#[tokio::test(start_paused = true)]
async fn real_upgrade_and_fragmented_catalogue_use_only_root_messages() {
    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        initialize(&mut p, "1.1.0").await;
        let req = list_request(&mut p).await;
        let bytes = reply(&req, json!({"items":[row(24)]}))
            .to_string()
            .into_bytes();
        let half = bytes.len() / 2;
        p.send(Message::Frame(Frame::message(
            bytes[..half].to_vec(),
            OpCode::Data(Data::Text),
            false,
        )))
        .await
        .unwrap();
        p.send(Message::Frame(Frame::message(
            bytes[half..].to_vec(),
            OpCode::Data(Data::Continue),
            true,
        )))
        .await
        .unwrap();
        let req = read_json(&mut p).await;
        assert_eq!(
            req,
            json!({"jsonrpc":"2.0","method":"unsubscribe","params":{"channel":"ahp-root://"}})
        );
        assert!(matches!(p.next().await, Some(Ok(Message::Close(_)))));
    });
    let mut o = observer();
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.view().is_none());
    assert!(t.read_once().await);
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert_eq!(attention(&t), Some(&Attention::NeedsYou));
    assert!(t.close().await);
    assert!(o.view().is_none());
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn root_changes_and_reverse_requests_do_not_emit_json_replies() {
    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        initialize(&mut p, "1.1.0").await;
        let req = list_request(&mut p).await;
        p.send(Message::Ping(vec![1, 2])).await.unwrap();
        assert!(matches!(p.next().await,Some(Ok(Message::Pong(bytes))) if bytes==[1,2]));
        send_json(&mut p,json!({"jsonrpc":"2.0","method":"root/sessionSummaryChanged","params":{"channel":"ahp-root://"}})).await;
        send_json(&mut p, reply(&req, json!({"items":[row(24)]}))).await;
        let req = list_request(&mut p).await;
        send_json(&mut p, reply(&req, json!({"items":[row(8)]}))).await;
        send_json(
            &mut p,
            json!({"jsonrpc":"2.0","id":99,"method":"resource/read","params":{}}),
        )
        .await;
        let req = list_request(&mut p).await;
        send_json(&mut p, reply(&req, json!({"items":[]}))).await;
        // Keep the stream open until the client explicitly closes.
        assert_eq!(read_json(&mut p).await["method"], "unsubscribe");
    });
    let mut o = observer();
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    assert!(t.refresh().await);
    assert!(t.read_once().await); // ping
    assert!(t.read_once().await); // notification
    assert!(t.read_once().await); // stale list
    assert!(t.view().is_none());
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert_eq!(attention(&t), Some(&Attention::Working));
    assert!(t.read_once().await); // reverse request
    assert!(t.view().is_none());
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert!(t.view().unwrap().2.is_empty());
    let _ = t.close().await;
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn disconnect_and_new_handshake_restore_only_fresh_catalogue() {
    let mut o = observer();
    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        normal_fixture(&mut p, vec![row(24)]).await;
        p.close(None).await.unwrap();
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert_eq!(attention(&t), Some(&Attention::NeedsYou));
    assert!(!t.read_once().await);
    assert!(t.view().is_none());
    drop(t);
    task.await.unwrap();
    assert!(o.view().is_none());

    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        normal_fixture(&mut p, vec![]).await;
        // A dropped driver must not send another JSON command.
        let next = p.next().await;
        assert!(!matches!(next, Some(Ok(Message::Text(_)))));
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert!(t.view().unwrap().2.is_empty());
    drop(t);
    assert!(o.view().is_none());
    task.await.unwrap();
}

// Tungstenite fixes the callback error type to a full HTTP response.
#[allow(clippy::result_large_err)]
#[tokio::test(start_paused = true)]
async fn refused_upgrade_and_unsupported_protocol_fail_closed() {
    let mut o = observer();
    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let result = accept_hdr_async(server, |req: &Request, _: Response| {
            assert_eq!(req.uri().query(), Some(TOKEN_QUERY));
            Err(tokio_tungstenite::tungstenite::http::Response::builder()
                .status(StatusCode::UNAUTHORIZED)
                .body(None)
                .unwrap())
        })
        .await;
        assert!(result.is_err());
    });
    assert!(FixtureTransport::connect(&mut o, client).await.is_none());
    assert!(o.view().is_none());
    task.await.unwrap();

    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        initialize(&mut p, "1.2.0").await;
        assert!(!matches!(p.next().await, Some(Ok(Message::Text(_)))));
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(!t.read_once().await);
    assert!(!t.refresh().await);
    assert!(t.view().is_none());
    drop(t);
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn binary_oversize_and_peer_eof_withdraw_a_live_view() {
    for failure in [0, 1, 2, 3] {
        let mut o = observer();
        let (client, server) = duplex(PIPE);
        let task = tokio::spawn(async move {
            let mut p = accept(server).await;
            normal_fixture(&mut p, vec![row(24)]).await;
            match failure {
                0 => {
                    let _ = p.send(Message::Binary(vec![1, 2])).await;
                }
                1 => {
                    let _ = p.send(Message::Text("x".repeat(MAX_FRAME + 1))).await;
                }
                2 => {
                    // Each frame fits independently; the reassembled message exceeds the cap.
                    let half = vec![b'x'; MAX_FRAME / 2 + 1];
                    if p.send(Message::Frame(Frame::message(
                        half.clone(),
                        OpCode::Data(Data::Text),
                        false,
                    )))
                    .await
                    .is_ok()
                    {
                        let _ = p
                            .send(Message::Frame(Frame::message(
                                half,
                                OpCode::Data(Data::Continue),
                                true,
                            )))
                            .await;
                    }
                }
                _ => {}
            }
        });
        let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
        assert!(t.read_once().await);
        assert!(t.refresh().await);
        assert!(t.read_once().await);
        assert_eq!(attention(&t), Some(&Attention::NeedsYou));
        assert!(!t.read_once().await);
        assert!(t.view().is_none());
        assert!(!t.refresh().await);
        drop(t);
        task.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn handshake_read_and_write_timeouts_withdraw_state() {
    let mut o = observer();
    let (client, _server) = duplex(PIPE);
    let start = Instant::now();
    assert!(FixtureTransport::connect(&mut o, client).await.is_none());
    assert_eq!(start.elapsed(), Duration::from_millis(DEADLINE_MS));
    assert!(o.view().is_none());

    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        let _ = read_json(&mut p).await;
        std::future::pending::<()>().await;
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    let start = Instant::now();
    assert!(!t.read_once().await);
    assert_eq!(start.elapsed(), Duration::from_millis(DEADLINE_MS));
    assert!(t.view().is_none());
    drop(t);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    let (client, server) = duplex(8);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        initialize(&mut p, "1.1.0").await;
        std::future::pending::<()>().await;
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    let start = Instant::now();
    assert!(!t.refresh().await);
    assert_eq!(start.elapsed(), Duration::from_millis(DEADLINE_MS));
    assert!(t.view().is_none());
    drop(t);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn cancellation_retires_the_stream_instead_of_exposing_stale_attention() {
    let mut o = observer();
    let (client, server) = duplex(PIPE);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        normal_fixture(&mut p, vec![row(24)]).await;
        std::future::pending::<()>().await;
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    assert!(t.refresh().await);
    assert!(t.read_once().await);
    assert_eq!(attention(&t), Some(&Attention::NeedsYou));
    tokio::select! {
        biased;
        _ = t.read_once() => panic!("peer is deliberately stalled"),
        _ = tokio::time::sleep(Duration::from_millis(1)) => {}
    }
    assert!(t.view().is_none());
    assert!(!t.refresh().await);
    drop(t);
    assert!(o.view().is_none());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn close_with_stalled_peer_obeys_the_operation_deadline() {
    let mut o = observer();
    let (client, server) = duplex(8);
    let task = tokio::spawn(async move {
        let mut p = accept(server).await;
        initialize(&mut p, "1.1.0").await;
        // No further reads: the generated unsubscribe cannot fit into
        // the bounded duplex buffer.
        std::future::pending::<()>().await;
    });
    let mut t = FixtureTransport::connect(&mut o, client).await.unwrap();
    assert!(t.read_once().await);
    let start = Instant::now();
    assert!(!t.close().await);
    assert_eq!(start.elapsed(), Duration::from_millis(DEADLINE_MS));
    assert!(o.view().is_none());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}
