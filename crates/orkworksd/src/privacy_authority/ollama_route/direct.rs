//! Single-owner direct HTTP/1 exchange. No connection driver is spawned: the
//! only application I/O occurs inside the admitted synchronous driver poll.
use super::{
    poll_guarded_send, AdmissionContext, GuardedResponse, GuardedSendError, QualifiedRoute,
    RouteError, MAX_RESPONSE_BYTES,
};
use http_body_util::{BodyExt, Full};
use hyper::{
    body::{Body, Bytes, Incoming},
    client::conn::http1,
    header, Method, Request, Response,
};
use hyper_util::rt::TokioIo;
use std::{cell::Cell, future::poll_fn, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::rustls::{
    self,
    pki_types::{ServerName, TrustAnchor},
    ClientConfig, RootCertStore,
};
use url::{Host, Position, Url};

pub(super) use tokio_rustls::TlsConnector;
pub(super) type QualifiedRequest = Request<Full<Bytes>>;

pub(super) fn tls_connector(
    roots: impl IntoIterator<Item = TrustAnchor<'static>>,
) -> Result<TlsConnector, RouteError> {
    let roots = RootCertStore {
        roots: roots.into_iter().collect(),
    };
    let mut config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| RouteError::Unavailable)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.enable_early_data = false;
    config.resumption = rustls::client::Resumption::disabled();
    Ok(TlsConnector::from(Arc::new(config)))
}

pub(super) fn make_request(
    endpoint: &Url,
    model: &str,
    prompt: &str,
) -> Result<QualifiedRequest, RouteError> {
    let body =
        serde_json::to_vec(&serde_json::json!({"model": model, "prompt": prompt, "stream": false}))
            .map_err(|_| RouteError::Unavailable)?;
    Request::builder()
        .method(Method::POST)
        .uri(endpoint.path())
        .header(
            header::HOST,
            &endpoint[Position::BeforeHost..Position::AfterPort],
        )
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len())
        .header(header::CONNECTION, "close")
        .body(Full::new(Bytes::from(body)))
        .map_err(|_| RouteError::Unavailable)
}

impl QualifiedRoute {
    pub(super) async fn connect_exchange<P: FnMut() -> bool>(
        &self,
        request: QualifiedRequest,
        admission: &mut AdmissionContext<'_, '_, P>,
        transmitted: &Cell<bool>,
        response_arrived: &Cell<bool>,
    ) -> Result<GuardedResponse, GuardedSendError> {
        let host = match self.endpoint.host().ok_or(GuardedSendError::Transport)? {
            Host::Domain(name) => name.to_owned(),
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => ip.to_string(),
        };
        let port = self
            .endpoint
            .port_or_known_default()
            .ok_or(GuardedSendError::Transport)?;
        // Address selection can try resolved addresses before connecting. No
        // request exists in the connection until the admitted HTTP driver runs.
        let stream = TcpStream::connect((host.as_str(), port))
            .await
            .map_err(|_| GuardedSendError::Transport)?;
        if let Some(tls) = &self.tls {
            let name = ServerName::try_from(host).map_err(|_| GuardedSendError::Transport)?;
            let stream = tls
                .connect(name, stream)
                .await
                .map_err(|_| GuardedSendError::Transport)?;
            exchange(stream, request, admission, transmitted, response_arrived).await
        } else {
            exchange(stream, request, admission, transmitted, response_arrived).await
        }
    }
}

pub(super) async fn exchange<I: AsyncRead + AsyncWrite + Unpin, P: FnMut() -> bool>(
    io: I,
    request: QualifiedRequest,
    admission: &mut AdmissionContext<'_, '_, P>,
    transmitted: &Cell<bool>,
    response_arrived: &Cell<bool>,
) -> Result<GuardedResponse, GuardedSendError> {
    let (mut sender, connection) = http1::handshake(TokioIo::new(io))
        .await
        .map_err(|_| GuardedSendError::Transport)?;
    // Hyper's default Connection future can gracefully shut down the IO at
    // completion, including a TLS close_notify/write. Never drain: poll the
    // driver without shutdown and drop its returned IO parts.
    let mut init = Some(move || connection.without_shutdown());
    let mut driver = None;
    let drive = poll_fn(|cx| {
        poll_guarded_send(&mut driver, &mut init, cx, admission, transmitted).map_err(|error| {
            match error {
                GuardedSendError::Blocked { reason, .. } if response_arrived.get() => {
                    GuardedSendError::DiscardedAfterSend(reason)
                }
                other => other,
            }
        })
    });
    let operation = async {
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| GuardedSendError::Transport)?;
        response_arrived.set(true);
        collect_response(response).await
    };
    tokio::pin!(drive);
    tokio::pin!(operation);
    tokio::select! {
        biased;
        result = &mut operation => result,
        result = &mut drive => {
            result?;
            // Driver completed normally; response data may still be in the
            // body channel. Never poll the completed connection again.
            operation.await
        }
    }
    // Drop the entire connection on every terminal path (including timeout
    // and cancellation in the caller), without graceful drain or shutdown.
}

async fn collect_response(
    response: Response<Incoming>,
) -> Result<GuardedResponse, GuardedSendError> {
    let status = response.status();
    if status.is_redirection() {
        return Err(GuardedSendError::RedirectRejected(status.as_u16()));
    }
    if !status.is_success() {
        return Err(GuardedSendError::HttpStatus(status.as_u16()));
    }
    let mut incoming = response.into_body();
    if incoming
        .size_hint()
        .upper()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err(GuardedSendError::OutputExceeded);
    }
    let mut body = Vec::new();
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|_| GuardedSendError::Transport)?;
        if let Ok(chunk) = frame.into_data() {
            if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(GuardedSendError::OutputExceeded);
            }
            body.extend_from_slice(&chunk);
        }
    }
    Ok(GuardedResponse {
        status: status.as_u16(),
        body,
    })
}
