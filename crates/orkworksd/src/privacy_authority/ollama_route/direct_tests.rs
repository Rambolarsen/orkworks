//! Synthetic local fixtures only; no real provider credentials or profile.
use super::direct::*;
use super::{
    tests::{guarded_request, route_binding},
    *,
};
use std::{
    io,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Waker},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, DuplexStream, ReadBuf},
    net::TcpListener,
    sync::oneshot,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
        RootCertStore, ServerConfig,
    },
    TlsAcceptor,
};

// Public, deliberately synthetic test CA and server credentials, valid 2020–2040.
// The CA key is not retained and production trust roots never contain this CA.
fn test_tls(trust: bool) -> (TlsConnector, TlsAcceptor) {
    let cert = CertificateDer::from(include_bytes!("fixtures/synthetic-server.der").as_slice());
    let key =
        PrivatePkcs8KeyDer::from(include_bytes!("fixtures/synthetic-server-key.der").as_slice());
    let server =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key.into())
            .unwrap();
    let mut roots = RootCertStore::empty();
    if trust {
        roots
            .add(CertificateDer::from(
                include_bytes!("fixtures/synthetic-ca.der").as_slice(),
            ))
            .unwrap();
    }
    (
        tls_connector(roots.roots).unwrap(),
        TlsAcceptor::from(Arc::new(server)),
    )
}

#[derive(Default)]
struct WriteWitness {
    active: AtomicBool,
    application: AtomicBool,
    denied: AtomicBool,
    attempts: AtomicUsize,
    bytes: AtomicUsize,
    flushes: AtomicUsize,
    shutdowns: AtomicUsize,
    wake: Mutex<Option<Waker>>,
}

// Observes exactly the I/O provided to Hyper, or to rustls BELOW encryption.
// Pause before admitting more bytes, without sleeping or timing races.
struct WitnessIo {
    inner: DuplexStream,
    witness: Arc<WriteWitness>,
    remaining: usize,
    pause: Option<oneshot::Sender<()>>,
}
impl WitnessIo {
    fn check(&self) {
        assert!(
            self.witness.active.load(Ordering::SeqCst),
            "I/O poll outside outer admission"
        );
        assert!(
            !self.witness.denied.load(Ordering::SeqCst),
            "I/O poll after denial"
        );
    }
}
impl AsyncRead for WitnessIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}
impl AsyncWrite for WitnessIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if !self.witness.application.load(Ordering::SeqCst) {
            return Pin::new(&mut self.inner).poll_write(cx, buf);
        }
        self.check();
        self.witness.attempts.fetch_add(1, Ordering::SeqCst);
        if self.remaining == 0 {
            *self.witness.wake.lock().unwrap() = Some(cx.waker().clone());
            if let Some(signal) = self.pause.take() {
                signal.send(()).unwrap();
            }
            return Poll::Pending;
        }
        let len = buf.len().min(self.remaining);
        let result = Pin::new(&mut self.inner).poll_write(cx, &buf[..len]);
        if let Poll::Ready(Ok(written)) = result {
            self.remaining -= written;
            self.witness.bytes.fetch_add(written, Ordering::SeqCst);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.witness.application.load(Ordering::SeqCst) {
            self.check();
            self.witness.flushes.fetch_add(1, Ordering::SeqCst);
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.witness.application.load(Ordering::SeqCst) {
            self.check();
            self.witness.shutdowns.fetch_add(1, Ordering::SeqCst);
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[derive(Clone, Copy)]
enum Denial {
    Revoke,
    Cancel,
    Timeout,
}

async fn witness_denied_exchange<I: AsyncRead + AsyncWrite + Unpin>(
    io: I,
    witness: Arc<WriteWitness>,
    paused: oneshot::Receiver<()>,
    denial: Denial,
    scheme: &str,
) -> GuardedSendError {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::new(temp.path().to_path_buf()));
    let route =
        QualifiedRoute::prepare_with(&format!("{scheme}://127.0.0.1:11434"), false).unwrap();
    let binding = route_binding(&route, "synthetic-model");
    let snapshot = store.approve(None, binding.clone()).unwrap();
    let grant = store.capture(&binding).unwrap().unwrap();
    let cancellation = Arc::new(AtomicBool::new(false));
    let control = InferenceControl::new(
        Instant::now() + Duration::from_secs(5),
        cancellation.clone(),
    );
    let before = Arc::clone(&witness);
    let store_for_denial = Arc::clone(&store);
    let timeout = matches!(denial, Denial::Timeout);
    let denier = tokio::spawn(async move {
        paused.await.unwrap();
        match denial {
            Denial::Revoke => {
                store_for_denial.revoke_all(snapshot.revision).unwrap();
            }
            Denial::Cancel => {
                cancellation.store(true, Ordering::SeqCst);
            }
            Denial::Timeout => {} // outer timeout drops the sole connection owner, without another poll
        }
        if !timeout {
            before.denied.store(true, Ordering::SeqCst);
            before.wake.lock().unwrap().take().unwrap().wake();
        }
    });
    let gate_witness = Arc::clone(&witness);
    let mut gate = move |start: &mut dyn FnMut() -> io::Result<()>| {
        assert!(!gate_witness.active.swap(true, Ordering::SeqCst));
        let answer = start();
        gate_witness.active.store(false, Ordering::SeqCst);
        Some(answer)
    };
    let mut proxy = || false;
    let mut admission = AdmissionContext {
        store: &store,
        binding: &binding,
        expected_grant: grant,
        outer_gate: &mut gate,
        proxy_configured: &mut proxy,
        control: Some(&control),
        deadline: Some(Instant::now() + Duration::from_secs(5)),
    };
    let transmitted = Cell::new(false);
    let response_arrived = Cell::new(false);
    let request = route
        .make_request("synthetic-model", "synthetic private-shaped prompt")
        .unwrap();
    witness.application.store(true, Ordering::SeqCst);
    let result = tokio::time::timeout(
        if timeout {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(5)
        },
        exchange(io, request, &mut admission, &transmitted, &response_arrived),
    )
    .await;
    denier.await.unwrap();
    if timeout {
        witness.denied.store(true, Ordering::SeqCst);
    }
    assert!(witness.denied.load(Ordering::SeqCst));
    assert!(
        witness.attempts.load(Ordering::SeqCst) > 0,
        "test never reached an actual write poll"
    );
    assert!(!witness.active.load(Ordering::SeqCst));
    assert!(!response_arrived.get());
    assert_eq!(
        witness.shutdowns.load(Ordering::SeqCst),
        0,
        "terminal path drained the connection"
    );
    match result {
        Ok(Err(error)) if !timeout => error,
        Err(_) if timeout => GuardedSendError::Timeout,
        other => panic!("unexpected synthetic exchange outcome: {other:?}"),
    }
}

#[tokio::test]
async fn actual_http_driver_never_writes_outside_admission_or_after_denial() {
    for (allowed_bytes, denial, expected) in [
        (0, Denial::Revoke, BlockedReason::GrantMissingOrStale),
        (7, Denial::Revoke, BlockedReason::GrantMissingOrStale),
        (7, Denial::Cancel, BlockedReason::Cancelled),
        (7, Denial::Timeout, BlockedReason::Cancelled), // timeout compared separately below
    ] {
        let (client, mut receiver) = tokio::io::duplex(4096);
        let witness = Arc::new(WriteWitness::default());
        let (tx, rx) = oneshot::channel();
        let io = WitnessIo {
            inner: client,
            witness: witness.clone(),
            remaining: allowed_bytes,
            pause: Some(tx),
        };
        let error = witness_denied_exchange(io, witness.clone(), rx, denial, "http").await;
        if matches!(denial, Denial::Timeout) {
            assert_eq!(error, GuardedSendError::Timeout);
        } else {
            assert_eq!(
                error,
                GuardedSendError::Blocked {
                    reason: expected,
                    maybe_transmitted: true
                }
            );
        }
        let mut bytes = Vec::new();
        receiver.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes.len(), allowed_bytes);
        assert_eq!(witness.bytes.load(Ordering::SeqCst), allowed_bytes);
    }
}

#[tokio::test]
async fn actual_tls_driver_drops_buffered_ciphertext_on_revocation() {
    for allowed_bytes in [0, 7] {
        let (client, server) = tokio::io::duplex(32768);
        let witness = Arc::new(WriteWitness::default());
        let (tx, rx) = oneshot::channel();
        let io = WitnessIo {
            inner: client,
            witness: witness.clone(),
            remaining: allowed_bytes,
            pause: Some(tx),
        };
        let (connector, acceptor) = test_tls(true);
        let receiver = tokio::spawn(async move {
            let mut tls = acceptor.accept(server).await.unwrap();
            let mut bytes = Vec::new();
            // A denied connection drops without TLS close_notify. No plaintext
            // may be reconstructed from the partial/blocked ciphertext.
            let _ = tls.read_to_end(&mut bytes).await;
            bytes
        });
        let tls = connector
            .connect(ServerName::try_from("localhost").unwrap(), io)
            .await
            .unwrap();
        let error =
            witness_denied_exchange(tls, witness.clone(), rx, Denial::Revoke, "https").await;
        assert_eq!(
            error,
            GuardedSendError::Blocked {
                reason: BlockedReason::GrantMissingOrStale,
                maybe_transmitted: true
            }
        );
        assert_eq!(witness.bytes.load(Ordering::SeqCst), allowed_bytes);
        assert!(tokio::time::timeout(Duration::from_secs(5), receiver)
            .await
            .unwrap()
            .unwrap()
            .is_empty());
    }
}

#[tokio::test]
async fn direct_tls_requires_trusted_certificate_and_exact_hostname() {
    for (trust, name, expected) in [
        (true, "localhost", true),
        (false, "localhost", false),
        (true, "other.invalid", false),
    ] {
        let (client, server) = tokio::io::duplex(32768);
        let (connector, acceptor) = test_tls(trust);
        let peer = tokio::spawn(async move { acceptor.accept(server).await.is_ok() });
        let result = connector
            .connect(ServerName::try_from(name).unwrap(), client)
            .await;
        assert_eq!(result.is_ok(), expected);
        // The server still needs to consume the client's Finished message.
        // Keep a successful client stream alive through peer handshake completion.
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .unwrap()
                .unwrap(),
            expected
        );
        drop(result);
    }
}

#[tokio::test]
async fn direct_tls_loopback_sends_exactly_one_qualified_post() {
    use http_body_util::{BodyExt, Full};
    use hyper::body::Bytes;
    use hyper::{server::conn::http1, service::service_fn, Response};
    use hyper_util::rt::TokioIo;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (connector, acceptor) = test_tls(true);
    let hits = Arc::new(AtomicUsize::new(0));
    let server_hits = hits.clone();
    let peer = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let stream = acceptor.accept(socket).await.unwrap();
        let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
            let hits = server_hits.clone();
            async move {
                assert_eq!(request.method(), hyper::Method::POST);
                assert_eq!(request.uri(), "/api/generate");
                assert_eq!(request.headers()[hyper::header::HOST], address.to_string());
                assert_eq!(
                    request.headers()[hyper::header::CONTENT_TYPE],
                    "application/json"
                );
                let length: usize = request.headers()[hyper::header::CONTENT_LENGTH]
                    .to_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                let body = request.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(body.len(), length);
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    serde_json::json!({"model":"synthetic-model","prompt":"synthetic prompt","stream":false})
                );
                hits.fetch_add(1, Ordering::SeqCst);
                Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from_static(
                    b"synthetic result",
                ))))
            }
        });
        // Client owns one connection. It may drop without TLS close_notify.
        let _ = http1::Builder::new()
            .serve_connection(TokioIo::new(stream), service)
            .await;
    });
    let mut route = QualifiedRoute::prepare_with(&format!("https://{address}"), false).unwrap();
    route.tls = Some(connector); // tests alone trust the synthetic CA
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    let binding = route_binding(&route, "synthetic-model");
    store.approve(None, binding.clone()).unwrap();
    let grant = store.capture(&binding).unwrap().unwrap();
    let mut gate = |start: &mut dyn FnMut() -> io::Result<()>| Some(start());
    let response = route
        .execute_guarded_with(
            &store,
            guarded_request(&binding, grant, "synthetic-model"),
            &mut gate,
            || false,
        )
        .await
        .unwrap();
    assert_eq!(response.body, b"synthetic result");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    tokio::time::timeout(Duration::from_secs(5), peer)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn direct_request_has_exact_origin_form_and_host_authority() {
    for (origin, host) in [
        ("http://[::1]:11434", "[::1]:11434"),
        ("https://[::1]", "[::1]"),
        ("https://localhost:8443", "localhost:8443"),
    ] {
        let route = QualifiedRoute::prepare_with(origin, false).unwrap();
        let request = route.make_request("synthetic-model", "test").unwrap();
        assert_eq!(request.uri(), "/api/generate");
        assert_eq!(request.headers()[hyper::header::HOST], host);
        assert_eq!(request.headers()[hyper::header::CONNECTION], "close");
        assert_eq!(
            request.headers()[hyper::header::CONTENT_TYPE],
            "application/json"
        );
    }
}

#[tokio::test]
async fn direct_connection_failure_after_request_does_not_retry() {
    use http_body_util::{BodyExt, Full};
    use hyper::body::Bytes;
    use hyper::{server::conn::http1, service::service_fn, Response};
    use hyper_util::rt::TokioIo;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let hits = Arc::new(AtomicUsize::new(0));
    let server_hits = hits.clone();
    let peer = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
            let hits = server_hits.clone();
            async move {
                let body = request.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    serde_json::json!({"model":"synthetic-model","prompt":"synthetic prompt","stream":false})
                );
                hits.fetch_add(1, Ordering::SeqCst);
                Err::<Response<Full<Bytes>>, _>(io::Error::other("synthetic close after request"))
            }
        });
        assert!(http1::Builder::new()
            .serve_connection(TokioIo::new(socket), service)
            .await
            .is_err());
        // Keep accepting across client termination; a queued second connection
        // is a failure even if it never delivers another full request.
        let second = tokio::select! {
            connection = listener.accept() => Some(connection.unwrap()),
            _ = done_rx => tokio::time::timeout(Duration::from_millis(100), listener.accept()).await.ok().map(Result::unwrap),
        };
        assert!(second.is_none(), "unexpected second application connection");
    });
    let route = QualifiedRoute::prepare_with(&format!("http://{address}"), false).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    let binding = route_binding(&route, "synthetic-model");
    store.approve(None, binding.clone()).unwrap();
    let grant = store.capture(&binding).unwrap().unwrap();
    let mut gate = |start: &mut dyn FnMut() -> io::Result<()>| Some(start());
    let response = route
        .execute_guarded_with(
            &store,
            guarded_request(&binding, grant, "synthetic-model"),
            &mut gate,
            || false,
        )
        .await;
    let _ = done_tx.send(());
    assert_eq!(response, Err(GuardedSendError::Transport));
    tokio::time::timeout(Duration::from_secs(5), peer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

async fn serve_synthetic_response<I: AsyncRead + AsyncWrite + Unpin>(io: I) {
    use http_body_util::{BodyExt, Full};
    use hyper::{body::Bytes, server::conn::http1, service::service_fn, Response};
    use hyper_util::rt::TokioIo;
    let service = service_fn(
        |request: hyper::Request<hyper::body::Incoming>| async move {
            let body = request.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                serde_json::json!({"model":"synthetic-model","prompt":"synthetic prompt","stream":false})
            );
            Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from_static(
                b"synthetic result",
            ))))
        },
    );
    // A successful completed client exchange still drops the owner without a
    // graceful TLS shutdown; the peer may observe EOF rather than close_notify.
    if let Err(error) = http1::Builder::new()
        .serve_connection(TokioIo::new(io), service)
        .await
    {
        eprintln!("synthetic witness server completion: {error:?}");
    }
}

async fn witness_successful_exchange<I: AsyncRead + AsyncWrite + Unpin>(
    io: I,
    witness: Arc<WriteWitness>,
    scheme: &str,
) {
    let route =
        QualifiedRoute::prepare_with(&format!("{scheme}://127.0.0.1:11434"), false).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    let binding = route_binding(&route, "synthetic-model");
    store.approve(None, binding.clone()).unwrap();
    let grant = store.capture(&binding).unwrap().unwrap();
    let gate_witness = witness.clone();
    let mut gate = move |start: &mut dyn FnMut() -> io::Result<()>| {
        assert!(!gate_witness.active.swap(true, Ordering::SeqCst));
        let answer = start();
        gate_witness.active.store(false, Ordering::SeqCst);
        Some(answer)
    };
    let mut proxy = || false;
    let mut admission = AdmissionContext {
        store: &store,
        binding: &binding,
        expected_grant: grant,
        outer_gate: &mut gate,
        proxy_configured: &mut proxy,
        control: None,
        deadline: Some(Instant::now() + Duration::from_secs(5)),
    };
    let transmitted = Cell::new(false);
    let response_arrived = Cell::new(false);
    witness.application.store(true, Ordering::SeqCst);
    let request = route
        .make_request("synthetic-model", "synthetic prompt")
        .unwrap();
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        exchange(io, request, &mut admission, &transmitted, &response_arrived),
    )
    .await
    .unwrap_or_else(|_| panic!("synthetic {scheme} exchange timed out"))
    .unwrap_or_else(|error| panic!("synthetic {scheme} exchange failed: {error:?}"));
    let response = finish_guarded_response(response, &mut admission).unwrap();
    assert_eq!(response.body, b"synthetic result");
    assert!(witness.attempts.load(Ordering::SeqCst) > 0);
    assert!(witness.bytes.load(Ordering::SeqCst) > 0);
    assert!(
        witness.flushes.load(Ordering::SeqCst) > 0,
        "no actual application flush was exercised"
    );
    assert_eq!(
        witness.shutdowns.load(Ordering::SeqCst),
        0,
        "completed driver gracefully drained the connection"
    );
    assert!(!witness.active.load(Ordering::SeqCst));
}

#[tokio::test]
async fn actual_http_and_tls_driver_flushes_are_admitted_on_success() {
    for tls in [false, true] {
        let (client, server) = tokio::io::duplex(32768);
        let witness = Arc::new(WriteWitness::default());
        let io = WitnessIo {
            inner: client,
            witness: witness.clone(),
            remaining: usize::MAX,
            pause: None,
        };
        if tls {
            let (connector, acceptor) = test_tls(true);
            let peer = tokio::spawn(async move {
                serve_synthetic_response(acceptor.accept(server).await.unwrap()).await
            });
            let stream = connector
                .connect(ServerName::try_from("localhost").unwrap(), io)
                .await
                .unwrap();
            witness_successful_exchange(stream, witness, "https").await;
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .unwrap()
                .unwrap();
        } else {
            let peer = tokio::spawn(serve_synthetic_response(server));
            witness_successful_exchange(io, witness, "http").await;
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .unwrap()
                .unwrap();
        }
    }
}
