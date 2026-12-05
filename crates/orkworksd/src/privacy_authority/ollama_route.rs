//! Non-activating qualification of a fixed Ollama HTTP route (#2174).
//! No caller sends through this owner yet. Future admission must recheck the
//! current route policy and existing workspace/provider/grant fences on every
//! request-start decision (including pending HTTP polls).
use super::{Binding, Error, Execution, Revision, Store};
use crate::providers::{InferenceControl, ProviderDispatchGate};
use reqwest::{Client, Request, Url};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    fmt,
    future::Future,
    pin::Pin,
    task::{Context as TaskContext, Poll},
    time::{Duration, Instant},
};

pub(crate) const MAX_RESPONSE_BYTES: usize = 64 * 1024;

// The initial direct-only policy deliberately rejects even NO_PROXY-exempt
// configurations. A configured but malformed or ambiguous proxy must not
// silently qualify as direct. Do not retain or disclose proxy values.
// The frozen reqwest/hyper-util graph has ambient-env matching only; the
// repository's check-ollama-route-policy.sh rejects a graph with OS proxy
// discovery or unreviewed versions. No dispatch is qualified by this source
// alone; the activated build must preserve that verified graph.
const PROXY_VARS: [&str; 6] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
];
const TRANSPORT_VERSION: &[u8] =
    b"orkworks:ollama:post:direct:no-redirect:reqwest-retry-never:v1\0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteError {
    InvalidEndpoint,
    ProxyUnqualified,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockedReason {
    BindingMismatch,
    ProxyUnqualified,
    OuterGateRejected,
    Cancelled,
    GrantMissingOrStale,
    AuthorityRecoveryRequired,
    AuthorityCorrupt,
    AuthorityUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuardedSendError {
    /// Denied before initial send (`maybe_transmitted == false`) or stopped on
    /// a later pending poll before response headers arrived (`maybe_transmitted == true`).
    Blocked {
        reason: BlockedReason,
        maybe_transmitted: bool,
    },
    /// Response arrived after send, but admission failed before returning output.
    DiscardedAfterSend(BlockedReason),
    RedirectRejected(u16),
    HttpStatus(u16),
    OutputExceeded,
    Timeout,
    Transport,
}

#[derive(Clone, Copy)]
pub(crate) struct GuardedRequest<'a> {
    pub(crate) binding: &'a Binding,
    pub(crate) expected_grant: Revision,
    pub(crate) model: &'a str,
    pub(crate) prompt: &'a str,
    pub(crate) timeout: Duration,
    pub(crate) control: Option<&'a InferenceControl>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GuardedResponse {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

impl fmt::Debug for GuardedResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuardedResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdmitFailure {
    Blocked(BlockedReason),
    Timeout,
}

/// The exact canonical origin, fixed request target, policy fingerprint, and
/// private client are derived together. Nothing is supplied by IPC. This is
/// transport identity, not proof of where the model ultimately executes.
pub(crate) struct QualifiedRoute {
    origin: String,
    endpoint: Url,
    fingerprint: String,
    client: Client,
}

struct AdmissionContext<'a, 'g, P> {
    store: &'a Store,
    binding: &'a Binding,
    expected_grant: Revision,
    outer_gate: &'a mut ProviderDispatchGate<'g>,
    proxy_configured: &'a mut P,
    control: Option<&'a InferenceControl>,
    deadline: Option<Instant>,
}

impl<P: FnMut() -> bool> AdmissionContext<'_, '_, P> {
    /// Composes caller's outer gate first, then proxy policy, then `Store::with_admission`
    /// as the innermost lock covering one synchronous start/poll decision.
    fn admit_once<T>(&mut self, action: impl FnOnce() -> T) -> Result<T, AdmitFailure> {
        check_control(self.control, self.deadline)?;
        let mut action = Some(action);
        let mut outcome: Option<Result<T, AdmitFailure>> = None;
        let store = self.store;
        let binding = self.binding;
        let expected_grant = self.expected_grant;
        let control = self.control;
        let deadline = self.deadline;
        let proxy_configured = &mut *self.proxy_configured;
        let mut guarded = || {
            if outcome.is_some() {
                return Err(std::io::Error::other("duplicate gate invocation"));
            }
            if let Err(failure) = check_control(control, deadline) {
                outcome = Some(Err(failure));
                return Ok(());
            }
            if proxy_configured() {
                outcome = Some(Err(AdmitFailure::Blocked(BlockedReason::ProxyUnqualified)));
                return Ok(());
            }
            outcome = Some(
                match store.with_admission(binding, expected_grant, || {
                    check_control(control, deadline)?;
                    if proxy_configured() {
                        return Err(AdmitFailure::Blocked(BlockedReason::ProxyUnqualified));
                    }
                    match action.take() {
                        Some(run) => Ok(run()),
                        None => Err(AdmitFailure::Blocked(BlockedReason::OuterGateRejected)),
                    }
                }) {
                    Ok(Some(Ok(value))) => Ok(value),
                    Ok(Some(Err(failure))) => Err(failure),
                    Ok(None) => Err(AdmitFailure::Blocked(BlockedReason::GrantMissingOrStale)),
                    Err(error) => Err(AdmitFailure::Blocked(map_store_error(error))),
                },
            );
            Ok(())
        };
        match (self.outer_gate)(&mut guarded) {
            Some(Ok(())) => {
                outcome.unwrap_or(Err(AdmitFailure::Blocked(BlockedReason::OuterGateRejected)))
            }
            None | Some(Err(_)) => Err(AdmitFailure::Blocked(BlockedReason::OuterGateRejected)),
        }
    }
}

impl QualifiedRoute {
    pub(crate) fn prepare(origin: &str) -> Result<Self, RouteError> {
        let route = Self::prepare_with(origin, configured_proxy())?;
        route.check_current()?;
        Ok(route)
    }

    fn prepare_with(origin: &str, configured: bool) -> Result<Self, RouteError> {
        let canonical = crate::providers::normalize_ollama_base_url(origin)
            .map_err(|_| RouteError::InvalidEndpoint)?;
        if canonical != origin {
            return Err(RouteError::InvalidEndpoint);
        }
        let endpoint = Url::parse(&format!("{canonical}/api/generate"))
            .map_err(|_| RouteError::InvalidEndpoint)?;
        check_proxy(configured)?;
        // Pin the already qualified direct route. This isn't a fallback from
        // a proxy: every proxy candidate in the qualified locked graph was
        // rejected above. Disable idle pooling so sockets are never reused
        // across requests or revocations.
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|_| RouteError::Unavailable)?;
        let mut hash = Sha256::new();
        hash.update(TRANSPORT_VERSION);
        hash.update(endpoint.as_str().as_bytes());
        Ok(Self {
            origin: canonical,
            endpoint,
            fingerprint: hex::encode(hash.finalize()),
            client,
        })
    }

    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    pub(crate) fn transport_fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(crate) fn execution(&self) -> Execution {
        // A direct application-level hop (even loopback) cannot establish
        // that inference runs on this device.
        Execution::Unknown
    }

    pub(crate) fn check_current(&self) -> Result<(), RouteError> {
        check_proxy(configured_proxy())
    }

    /// Construct, but do not send, the only request qualified by this owner.
    /// Keep the request private: a detached Request could be sent by a client
    /// with a different policy. Future guarded execution belongs in this owner.
    /// Lower-level pre-transmission connection recovery remains an activation
    /// qualification concern; this check does not replace live admission.
    fn build_request(&self, model: &str, prompt: &str) -> Result<Request, RouteError> {
        self.check_current()?;
        self.make_request(model, prompt)
    }

    fn make_request(&self, model: &str, prompt: &str) -> Result<Request, RouteError> {
        self.client
            .post(self.endpoint.clone())
            .json(&serde_json::json!({"model": model, "prompt": prompt, "stream": false}))
            .build()
            .map_err(|_| RouteError::Unavailable)
    }

    pub(crate) fn matches_binding(&self, binding: &Binding, model: &str) -> bool {
        binding.valid()
            && binding.provider == "ollama"
            && binding.endpoint.as_deref() == Some(self.origin.as_str())
            && binding.transport_fingerprint == self.fingerprint
            && binding.execution == self.execution()
            && !model.is_empty()
            && binding.model == model
    }

    /// Execute one guarded POST `/api/generate` through this qualified direct
    /// owner. Composes caller's outer dispatch gate first, then route policy,
    /// then `Store::with_admission` as the innermost lock on initial send, on
    /// every pending HTTP poll, and again before returning response bytes.
    /// Locks are never held across `.await`. Because `Store::with_admission`
    /// acquires the cross-process lock file synchronously on each poll, future
    /// callers should drive this off shared Tokio worker threads (matching
    /// `HttpRunner`'s dedicated blocking HTTP path). No live caller activates
    /// this yet.
    pub(crate) async fn execute_guarded(
        &self,
        store: &Store,
        request: GuardedRequest<'_>,
        outer_gate: &mut ProviderDispatchGate<'_>,
    ) -> Result<GuardedResponse, GuardedSendError> {
        self.execute_guarded_with(store, request, outer_gate, configured_proxy)
            .await
    }

    async fn execute_guarded_with<P: FnMut() -> bool>(
        &self,
        store: &Store,
        request: GuardedRequest<'_>,
        outer_gate: &mut ProviderDispatchGate<'_>,
        mut proxy_configured: P,
    ) -> Result<GuardedResponse, GuardedSendError> {
        if is_cancelled(request.control) {
            return Err(GuardedSendError::Blocked {
                reason: BlockedReason::Cancelled,
                maybe_transmitted: false,
            });
        }
        let effective_timeout = request
            .control
            .map_or(request.timeout, |c| c.remaining().min(request.timeout));
        if effective_timeout.is_zero() {
            return Err(GuardedSendError::Timeout);
        }
        if !self.matches_binding(request.binding, request.model) {
            return Err(GuardedSendError::Blocked {
                reason: BlockedReason::BindingMismatch,
                maybe_transmitted: false,
            });
        }
        if proxy_configured() {
            return Err(GuardedSendError::Blocked {
                reason: BlockedReason::ProxyUnqualified,
                maybe_transmitted: false,
            });
        }
        let http_request = self
            .make_request(request.model, request.prompt)
            .map_err(|_| GuardedSendError::Transport)?;

        let transmitted = Cell::new(false);
        let response_arrived = Cell::new(false);
        let deadline = Instant::now().checked_add(effective_timeout);
        let mut admission = AdmissionContext {
            store,
            binding: request.binding,
            expected_grant: request.expected_grant,
            outer_gate,
            proxy_configured: &mut proxy_configured,
            control: request.control,
            deadline,
        };

        let operation = async {
            let response = self
                .send_guarded_request(http_request, &mut admission, &transmitted)
                .await?;
            response_arrived.set(true);
            finish_guarded_response(response, &mut admission).await
        };

        let timed = tokio::time::timeout(effective_timeout, async {
            if let Some(ctrl) = request.control {
                tokio::select! {
                    biased;
                    result = operation => result,
                    _ = wait_cancelled(ctrl) => Err(cancelled_error(
                        response_arrived.get(),
                        transmitted.get(),
                    )),
                }
            } else {
                operation.await
            }
        })
        .await;

        match timed {
            Ok(result) => result,
            Err(_) if is_cancelled(request.control) => {
                Err(cancelled_error(response_arrived.get(), transmitted.get()))
            }
            Err(_) => Err(GuardedSendError::Timeout),
        }
    }

    async fn send_guarded_request<P: FnMut() -> bool>(
        &self,
        request: Request,
        admission: &mut AdmissionContext<'_, '_, P>,
        transmitted: &Cell<bool>,
    ) -> Result<reqwest::Response, GuardedSendError> {
        let client = self.client.clone();
        let mut init = Some(Box::new(move || client.execute(request)) as Box<dyn FnOnce() -> _>);
        let mut send_fut = None;
        std::future::poll_fn(|cx| {
            poll_guarded_send(&mut send_fut, &mut init, cx, admission, transmitted)
        })
        .await
    }
}

async fn finish_guarded_response<P: FnMut() -> bool>(
    response: reqwest::Response,
    admission: &mut AdmissionContext<'_, '_, P>,
) -> Result<GuardedResponse, GuardedSendError> {
    let status = response.status();
    if status.is_redirection() {
        return Err(GuardedSendError::RedirectRejected(status.as_u16()));
    }
    if !status.is_success() {
        return Err(GuardedSendError::HttpStatus(status.as_u16()));
    }
    let body = read_bounded_body(response).await?;

    // Revalidate outer gate -> route policy -> privacy store before
    // exposing response bytes; once sent, stale output is discarded.
    admission
        .admit_once(|| ())
        .map_err(|failure| match failure {
            AdmitFailure::Blocked(reason) => GuardedSendError::DiscardedAfterSend(reason),
            AdmitFailure::Timeout => GuardedSendError::Timeout,
        })?;

    Ok(GuardedResponse {
        status: status.as_u16(),
        body,
    })
}

fn is_cancelled(control: Option<&InferenceControl>) -> bool {
    control.is_some_and(InferenceControl::is_cancelled)
}

fn check_control(
    control: Option<&InferenceControl>,
    deadline: Option<Instant>,
) -> Result<(), AdmitFailure> {
    if is_cancelled(control) {
        return Err(AdmitFailure::Blocked(BlockedReason::Cancelled));
    }
    if control.is_some_and(|c| c.remaining().is_zero())
        || deadline.is_some_and(|d| Instant::now() >= d)
    {
        return Err(AdmitFailure::Timeout);
    }
    Ok(())
}

fn cancelled_error(response_arrived: bool, maybe_transmitted: bool) -> GuardedSendError {
    if response_arrived {
        GuardedSendError::DiscardedAfterSend(BlockedReason::Cancelled)
    } else {
        GuardedSendError::Blocked {
            reason: BlockedReason::Cancelled,
            maybe_transmitted,
        }
    }
}

async fn wait_cancelled(control: &InferenceControl) {
    while !control.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn read_bounded_body(mut response: reqwest::Response) -> Result<Vec<u8>, GuardedSendError> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err(GuardedSendError::OutputExceeded);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| GuardedSendError::Transport)?
    {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(GuardedSendError::OutputExceeded);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn map_store_error(error: Error) -> BlockedReason {
    match error {
        Error::RecoveryRequired(_) => BlockedReason::AuthorityRecoveryRequired,
        Error::Invalid => BlockedReason::AuthorityCorrupt,
        Error::Unavailable | Error::Conflict | Error::Limit => BlockedReason::AuthorityUnavailable,
    }
}

fn poll_guarded_send<F, R, E, P>(
    send_fut: &mut Option<Pin<Box<F>>>,
    init_fut: &mut Option<Box<dyn FnOnce() -> F>>,
    cx: &mut TaskContext<'_>,
    admission: &mut AdmissionContext<'_, '_, P>,
    transmitted: &Cell<bool>,
) -> Poll<Result<R, GuardedSendError>>
where
    F: Future<Output = Result<R, E>>,
    P: FnMut() -> bool,
{
    match admission.admit_once(|| {
        if send_fut.is_none() {
            let Some(init) = init_fut.take() else {
                return Poll::Ready(Err(GuardedSendError::Transport));
            };
            transmitted.set(true);
            *send_fut = Some(Box::pin(init()));
        }
        match send_fut.as_mut() {
            Some(fut) => fut
                .as_mut()
                .poll(cx)
                .map_err(|_| GuardedSendError::Transport),
            None => Poll::Ready(Err(GuardedSendError::Transport)),
        }
    }) {
        Ok(Poll::Pending) => Poll::Pending,
        Ok(Poll::Ready(result)) => {
            *send_fut = None;
            Poll::Ready(result)
        }
        Err(AdmitFailure::Blocked(reason)) => {
            // Compute after admit_once: outer_gate could fail or invoke twice
            // after client.execute() already ran on the initial poll.
            let maybe_transmitted = transmitted.get() || send_fut.is_some();
            // Drop any in-flight send future immediately so hyper aborts the request.
            *send_fut = None;
            Poll::Ready(Err(GuardedSendError::Blocked {
                reason,
                maybe_transmitted,
            }))
        }
        Err(AdmitFailure::Timeout) => {
            *send_fut = None;
            Poll::Ready(Err(GuardedSendError::Timeout))
        }
    }
}

fn configured_proxy() -> bool {
    PROXY_VARS
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
}

fn check_proxy(configured: bool) -> Result<(), RouteError> {
    if configured {
        Err(RouteError::ProxyUnqualified)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy_authority::Execution;

    #[test]
    fn fixed_route_rejects_noncanonical_origins_and_unknown_execution_is_explicit() {
        for invalid in [
            "http://localhost:11434/",
            "http://localhost:11434/api/generate",
            "https://user:secret@localhost",
            "ftp://localhost",
            "http://localhost/?token=value",
        ] {
            assert!(matches!(
                QualifiedRoute::prepare_with(invalid, false),
                Err(RouteError::InvalidEndpoint)
            ));
        }
        let route = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false).unwrap();
        assert_eq!(route.origin(), "http://127.0.0.1:11434");
        assert_eq!(route.execution(), Execution::Unknown);
        let request = route
            .make_request("synthetic-model", "synthetic prompt")
            .unwrap();
        assert_eq!(
            request.url().as_str(),
            "http://127.0.0.1:11434/api/generate"
        );
        assert_eq!(request.method(), reqwest::Method::POST);
        let body: serde_json::Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"model": "synthetic-model", "prompt": "synthetic prompt", "stream": false})
        );
        assert_eq!(route.transport_fingerprint().len(), 64);
        let same = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false).unwrap();
        let changed = QualifiedRoute::prepare_with("http://127.0.0.1:11435", false).unwrap();
        assert_eq!(route.transport_fingerprint(), same.transport_fingerprint());
        assert_ne!(
            route.transport_fingerprint(),
            changed.transport_fingerprint()
        );
        let tls = QualifiedRoute::prepare_with("https://127.0.0.1:11434", false).unwrap();
        assert_ne!(route.transport_fingerprint(), tls.transport_fingerprint());
    }

    #[test]
    fn configured_proxy_is_not_qualified_as_direct() {
        assert!(matches!(
            QualifiedRoute::prepare_with("http://127.0.0.1:11434", true),
            Err(RouteError::ProxyUnqualified)
        ));
        assert_eq!(check_proxy(true), Err(RouteError::ProxyUnqualified));
        assert_eq!(check_proxy(false), Ok(()));
    }

    #[test]
    #[ignore = "child only: controlled proxy environment, no network sends"]
    fn current_policy_probe() {
        let expected = std::env::var("ORKWORKS_QUALIFIED_ROUTE_TEST").unwrap();
        match expected.as_str() {
            "direct" => {
                let route = QualifiedRoute::prepare("http://127.0.0.1:11434").unwrap();
                let request = route
                    .build_request("synthetic-model", "synthetic prompt")
                    .unwrap();
                assert_eq!(
                    request.url().as_str(),
                    "http://127.0.0.1:11434/api/generate"
                );
            }
            "blocked" => {
                assert!(matches!(
                    QualifiedRoute::prepare("http://127.0.0.1:11434"),
                    Err(RouteError::ProxyUnqualified)
                ));
                // Even an already-prepared route must fail closed via real env check
                // without opening a socket when a proxy variable is present.
                let route = QualifiedRoute::prepare_with("http://127.0.0.1:9", false).unwrap();
                let temp = tempfile::tempdir().unwrap();
                let store = Store::new(temp.path().to_path_buf());
                let binding = route_binding(&route, "synthetic-model");
                store.approve(None, binding.clone()).unwrap();
                let grant = store.capture(&binding).unwrap().unwrap();
                let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let res = rt.block_on(route.execute_guarded(
                    &store,
                    guarded_request(&binding, grant, "synthetic-model"),
                    &mut gate,
                ));
                assert_eq!(
                    res,
                    Err(GuardedSendError::Blocked {
                        reason: BlockedReason::ProxyUnqualified,
                        maybe_transmitted: false,
                    })
                );
            }
            _ => panic!("unknown fixture expectation"),
        }
    }

    #[test]
    fn actual_environment_policy_does_not_ignore_configured_proxy() {
        // Each child has a controlled synthetic environment. No request is sent
        // and the running test process's proxy configuration is untouched.
        let configured_values = PROXY_VARS
            .iter()
            .copied()
            .map(|key| Some((key, "http://127.0.0.1:8")));
        for configured in std::iter::once(None)
            .chain(configured_values)
            .chain([Some(("HTTP_PROXY", "invalid proxy setting"))])
        {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args([
                "--exact",
                "privacy_authority::ollama_route::tests::current_policy_probe",
                "--ignored",
            ]);
            for key in PROXY_VARS {
                command.env_remove(key);
            }
            command.env_remove("NO_PROXY").env_remove("no_proxy");
            if let Some((key, value)) = configured {
                command.env(key, value);
                command.env("NO_PROXY", "*");
            }
            let output = command
                .env(
                    "ORKWORKS_QUALIFIED_ROUTE_TEST",
                    if configured.is_some() {
                        "blocked"
                    } else {
                        "direct"
                    },
                )
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "qualified route child failed for {configured:?}"
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
    }

    fn route_binding(route: &QualifiedRoute, model: &str) -> Binding {
        Binding {
            workspace: crate::privacy_authority::WorkspaceScope {
                canonical_path: std::env::temp_dir()
                    .join("orkworks-ollama-guarded-test")
                    .to_str()
                    .unwrap()
                    .into(),
                directory_fingerprint: "a".repeat(64),
            },
            purpose: crate::privacy_authority::Purpose::Peon,
            provider: "ollama".into(),
            transport_fingerprint: route.transport_fingerprint().into(),
            model: model.into(),
            endpoint: Some(route.origin().into()),
            execution: route.execution(),
            context: crate::privacy_authority::Context::PeonTerminal,
            exclusions: Vec::new(),
            disclosure_version: 1,
        }
    }

    fn guarded_request<'a>(
        binding: &'a Binding,
        expected_grant: Revision,
        model: &'a str,
    ) -> GuardedRequest<'a> {
        GuardedRequest {
            binding,
            expected_grant,
            model,
            prompt: "synthetic prompt",
            timeout: Duration::from_secs(5),
            control: None,
        }
    }

    async fn spawn_router(app: axum::Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn guarded_send_delivers_exact_request_when_admitted_and_preserves_lock_order() {
        use axum::{routing::post, Json};
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc, Mutex,
        };

        let hits = Arc::new(AtomicUsize::new(0));
        let received = Arc::new(Mutex::new(None::<serde_json::Value>));
        let hits_clone = Arc::clone(&hits);
        let received_clone = Arc::clone(&received);
        let app = axum::Router::new().route(
            "/api/generate",
            post(move |Json(payload): Json<serde_json::Value>| {
                let hits = Arc::clone(&hits_clone);
                let received = Arc::clone(&received_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    *received.lock().unwrap() = Some(payload);
                    (axum::http::StatusCode::OK, r#"{"response":"synthetic-ok"}"#)
                }
            }),
        );
        let (origin, server) = spawn_router(app).await;
        let route = QualifiedRoute::prepare_with(&origin, false).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().to_path_buf());
        let binding = route_binding(&route, "synthetic-model");
        assert!(route.matches_binding(&binding, "synthetic-model"));
        store.approve(None, binding.clone()).unwrap();
        let grant = store.capture(&binding).unwrap().unwrap();

        let gate_calls = Arc::new(AtomicUsize::new(0));
        let gate_active = Arc::new(AtomicBool::new(false));
        let gate_calls_ref = Arc::clone(&gate_calls);
        let gate_active_ref = Arc::clone(&gate_active);
        let mut gate = move |start: &mut dyn FnMut() -> std::io::Result<()>| {
            assert!(
                !gate_active_ref.swap(true, Ordering::SeqCst),
                "outer gate re-entered while held"
            );
            gate_calls_ref.fetch_add(1, Ordering::SeqCst);
            let result = start();
            gate_active_ref.store(false, Ordering::SeqCst);
            Some(result)
        };

        let response = route
            .execute_guarded_with(
                &store,
                guarded_request(&binding, grant, "synthetic-model"),
                &mut gate,
                || false,
            )
            .await
            .unwrap();

        assert_eq!(response.status, 200);
        assert_eq!(response.body, br#"{"response":"synthetic-ok"}"#);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            received.lock().unwrap().as_ref().unwrap(),
            &serde_json::json!({
                "model": "synthetic-model",
                "prompt": "synthetic prompt",
                "stream": false
            })
        );
        assert!(
            gate_calls.load(Ordering::SeqCst) >= 2,
            "outer gate must guard both send admission and final output admission"
        );
        assert!(!gate_active.load(Ordering::SeqCst));
        server.abort();
    }

    #[tokio::test]
    async fn guarded_send_blocks_before_transmission_with_zero_receiver_hits() {
        use axum::routing::post;
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc,
        };

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let app = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let hits = Arc::clone(&hits_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (axum::http::StatusCode::OK, "unexpected")
                }
            }),
        );
        let (origin, server) = spawn_router(app).await;
        let route = QualifiedRoute::prepare_with(&origin, false).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().to_path_buf());
        let binding = route_binding(&route, "synthetic-model");
        let mut allow_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());

        // 1. Missing grant (unconfigured store)
        let req_missing = guarded_request(&binding, Revision::new(), "synthetic-model");
        assert_eq!(
            route
                .execute_guarded_with(&store, req_missing, &mut allow_gate, || false)
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::GrantMissingOrStale,
                maybe_transmitted: false,
            })
        );

        // 2-3. Revoked grant and ABA revoke+regrant with stale revision
        let first = store.approve(None, binding.clone()).unwrap();
        let old_grant = store.capture(&binding).unwrap().unwrap();
        let revoked = store.revoke_all(first.revision).unwrap();
        assert_eq!(
            route
                .execute_guarded_with(
                    &store,
                    guarded_request(&binding, old_grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::GrantMissingOrStale,
                maybe_transmitted: false,
            })
        );
        store.approve(revoked.revision, binding.clone()).unwrap();
        let current_grant = store.capture(&binding).unwrap().unwrap();
        assert_ne!(old_grant, current_grant);
        assert_eq!(
            route
                .execute_guarded_with(
                    &store,
                    guarded_request(&binding, old_grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::GrantMissingOrStale,
                maybe_transmitted: false,
            })
        );

        // 4. Binding mismatches (provider, model, endpoint, fingerprint, execution)
        let mut wrong_provider = binding.clone();
        wrong_provider.provider = "codex".into();
        let mut wrong_endpoint = binding.clone();
        wrong_endpoint.endpoint = Some("http://127.0.0.1:9".into());
        let mut wrong_fp = binding.clone();
        wrong_fp.transport_fingerprint = "0".repeat(64);
        let mut wrong_exec = binding.clone();
        wrong_exec.execution = Execution::Local;
        for (bad_binding, model) in [
            (&wrong_provider, "synthetic-model"),
            (&binding, "other-model"),
            (&wrong_endpoint, "synthetic-model"),
            (&wrong_fp, "synthetic-model"),
            (&wrong_exec, "synthetic-model"),
        ] {
            assert_eq!(
                route
                    .execute_guarded_with(
                        &store,
                        guarded_request(bad_binding, current_grant, model),
                        &mut allow_gate,
                        || false,
                    )
                    .await,
                Err(GuardedSendError::Blocked {
                    reason: BlockedReason::BindingMismatch,
                    maybe_transmitted: false,
                })
            );
        }

        // 5. Configured proxy
        let valid_req = guarded_request(&binding, current_grant, "synthetic-model");
        assert_eq!(
            route
                .execute_guarded_with(&store, valid_req, &mut allow_gate, || true)
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::ProxyUnqualified,
                maybe_transmitted: false,
            })
        );

        // 6. Outer gate rejects (None), errors (Some(Err)), or skips callback (fail closed)
        let mut reject_none = |_: &mut dyn FnMut() -> std::io::Result<()>| None;
        let mut reject_err = |_: &mut dyn FnMut() -> std::io::Result<()>| {
            Some(Err(std::io::Error::other("stale outer owner")))
        };
        let mut noop_gate = |_: &mut dyn FnMut() -> std::io::Result<()>| Some(Ok(()));
        for gate in [
            &mut reject_none as &mut ProviderDispatchGate<'_>,
            &mut reject_err,
            &mut noop_gate,
        ] {
            assert_eq!(
                route
                    .execute_guarded_with(&store, valid_req, gate, || false)
                    .await,
                Err(GuardedSendError::Blocked {
                    reason: BlockedReason::OuterGateRejected,
                    maybe_transmitted: false,
                })
            );
        }

        // 7. Cancelled control
        let cancelled = InferenceControl::new(
            std::time::Instant::now() + Duration::from_secs(5),
            Arc::new(AtomicBool::new(true)),
        );
        let mut cancelled_req = valid_req;
        cancelled_req.control = Some(&cancelled);
        assert_eq!(
            route
                .execute_guarded_with(&store, cancelled_req, &mut allow_gate, || false)
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::Cancelled,
                maybe_transmitted: false,
            })
        );

        // 8. Zero timeout, already-expired control deadline, and deadline expiring inside outer gate
        let mut zero_timeout = valid_req;
        zero_timeout.timeout = Duration::ZERO;
        assert_eq!(
            route
                .execute_guarded_with(&store, zero_timeout, &mut allow_gate, || false)
                .await,
            Err(GuardedSendError::Timeout)
        );
        let expired_control = InferenceControl::new(
            Instant::now()
                .checked_sub(Duration::from_millis(1))
                .unwrap_or_else(Instant::now),
            Arc::new(AtomicBool::new(false)),
        );
        let mut expired_req = valid_req;
        expired_req.control = Some(&expired_control);
        assert_eq!(
            route
                .execute_guarded_with(&store, expired_req, &mut allow_gate, || false)
                .await,
            Err(GuardedSendError::Timeout)
        );
        let mut delaying_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| {
            std::thread::sleep(Duration::from_millis(25));
            Some(start())
        };
        let mut short_deadline_req = valid_req;
        short_deadline_req.timeout = Duration::from_millis(5);
        assert_eq!(
            route
                .execute_guarded_with(&store, short_deadline_req, &mut delaying_gate, || false)
                .await,
            Err(GuardedSendError::Timeout)
        );

        // 9. Corrupt authority document
        let corrupt_dir = tempfile::tempdir().unwrap();
        let corrupt_store = Store::new(corrupt_dir.path().to_path_buf());
        corrupt_store.approve(None, binding.clone()).unwrap();
        let corrupt_grant = corrupt_store.capture(&binding).unwrap().unwrap();
        std::fs::write(
            corrupt_dir.path().join("privacy").join("authority.json"),
            b"{",
        )
        .unwrap();
        assert_eq!(
            route
                .execute_guarded_with(
                    &corrupt_store,
                    guarded_request(&binding, corrupt_grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::AuthorityCorrupt,
                maybe_transmitted: false,
            })
        );

        // 10. Pending publication marker -> recovery required
        let pending_dir = tempfile::tempdir().unwrap();
        let pending_store = Store::new(pending_dir.path().to_path_buf());
        pending_store.approve(None, binding.clone()).unwrap();
        let pending_grant = pending_store.capture(&binding).unwrap().unwrap();
        std::fs::write(
            pending_dir
                .path()
                .join("privacy")
                .join(".publication-pending"),
            uuid::Uuid::new_v4().to_string(),
        )
        .unwrap();
        assert_eq!(
            route
                .execute_guarded_with(
                    &pending_store,
                    guarded_request(&binding, pending_grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::AuthorityRecoveryRequired,
                maybe_transmitted: false,
            })
        );

        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "blocked guarded sends must never transmit to receiver"
        );
        server.abort();
    }

    #[test]
    fn guarded_send_rechecks_outer_gate_proxy_and_grant_on_every_pending_poll() {
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc, Mutex,
        };

        enum SecondPollTrigger {
            RevokeGrant,
            ProxyAppears,
            OuterGateRejects,
            Cancelled,
            DeadlineExpired,
        }

        let mut cx = TaskContext::from_waker(std::task::Waker::noop());

        for (trigger, expected_error) in [
            (
                SecondPollTrigger::RevokeGrant,
                GuardedSendError::Blocked {
                    reason: BlockedReason::GrantMissingOrStale,
                    maybe_transmitted: true,
                },
            ),
            (
                SecondPollTrigger::ProxyAppears,
                GuardedSendError::Blocked {
                    reason: BlockedReason::ProxyUnqualified,
                    maybe_transmitted: true,
                },
            ),
            (
                SecondPollTrigger::OuterGateRejects,
                GuardedSendError::Blocked {
                    reason: BlockedReason::OuterGateRejected,
                    maybe_transmitted: true,
                },
            ),
            (
                SecondPollTrigger::Cancelled,
                GuardedSendError::Blocked {
                    reason: BlockedReason::Cancelled,
                    maybe_transmitted: true,
                },
            ),
            (
                SecondPollTrigger::DeadlineExpired,
                GuardedSendError::Timeout,
            ),
        ] {
            let route = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false).unwrap();
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().to_path_buf());
            let binding = route_binding(&route, "synthetic-model");
            let snapshot = store.approve(None, binding.clone()).unwrap();
            let grant = store.capture(&binding).unwrap().unwrap();

            let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
            let polls = Arc::new(AtomicUsize::new(0));
            let dropped = Arc::new(AtomicBool::new(false));
            struct TrackedPending {
                polls: Arc<AtomicUsize>,
                events: Arc<Mutex<Vec<&'static str>>>,
                dropped: Arc<AtomicBool>,
            }
            impl Future for TrackedPending {
                type Output = Result<(), ()>;
                fn poll(self: Pin<&mut Self>, _cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
                    self.events.lock().unwrap().push("poll");
                    self.polls.fetch_add(1, Ordering::SeqCst);
                    Poll::Pending
                }
            }
            impl Drop for TrackedPending {
                fn drop(&mut self) {
                    self.dropped.store(true, Ordering::SeqCst);
                }
            }

            let polls_clone = Arc::clone(&polls);
            let events_clone = Arc::clone(&events);
            let dropped_clone = Arc::clone(&dropped);
            let mut init: Option<Box<dyn FnOnce() -> TrackedPending>> = Some(Box::new(move || {
                events_clone.lock().unwrap().push("init");
                TrackedPending {
                    polls: polls_clone,
                    events: events_clone,
                    dropped: dropped_clone,
                }
            }));
            let mut send_fut: Option<Pin<Box<TrackedPending>>> = None;
            let transmitted = Cell::new(false);

            let gate_allow = Arc::new(AtomicBool::new(true));
            let gate_allow_ref = Arc::clone(&gate_allow);
            let events_gate = Arc::clone(&events);
            let mut gate = move |start: &mut dyn FnMut() -> std::io::Result<()>| {
                events_gate.lock().unwrap().push("outer_enter");
                if !gate_allow_ref.load(Ordering::SeqCst) {
                    events_gate.lock().unwrap().push("outer_reject");
                    return None;
                }
                let result = start();
                events_gate.lock().unwrap().push("outer_exit");
                Some(result)
            };

            let proxy_on = Arc::new(AtomicBool::new(false));
            let proxy_on_ref = Arc::clone(&proxy_on);
            let mut proxy_fn = move || proxy_on_ref.load(Ordering::SeqCst);
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let control = InferenceControl::new(
                std::time::Instant::now() + Duration::from_secs(5),
                Arc::clone(&cancel_flag),
            );
            let mut admission = AdmissionContext {
                store: &store,
                binding: &binding,
                expected_grant: grant,
                outer_gate: &mut gate,
                proxy_configured: &mut proxy_fn,
                control: Some(&control),
                deadline: Some(Instant::now() + Duration::from_secs(5)),
            };

            assert!(matches!(
                poll_guarded_send(
                    &mut send_fut,
                    &mut init,
                    &mut cx,
                    &mut admission,
                    &transmitted
                ),
                Poll::Pending
            ));
            assert_eq!(polls.load(Ordering::SeqCst), 1);
            assert!(transmitted.get());
            assert_eq!(
                *events.lock().unwrap(),
                vec!["outer_enter", "init", "poll", "outer_exit"]
            );

            match trigger {
                SecondPollTrigger::RevokeGrant => {
                    store.revoke_all(snapshot.revision).unwrap();
                }
                SecondPollTrigger::ProxyAppears => {
                    proxy_on.store(true, Ordering::SeqCst);
                }
                SecondPollTrigger::OuterGateRejects => {
                    gate_allow.store(false, Ordering::SeqCst);
                }
                SecondPollTrigger::Cancelled => {
                    cancel_flag.store(true, Ordering::SeqCst);
                }
                SecondPollTrigger::DeadlineExpired => {
                    admission.deadline = Some(
                        Instant::now()
                            .checked_sub(Duration::from_millis(1))
                            .unwrap_or_else(Instant::now),
                    );
                }
            }

            let second = poll_guarded_send(
                &mut send_fut,
                &mut init,
                &mut cx,
                &mut admission,
                &transmitted,
            );
            assert_eq!(second, Poll::Ready(Err(expected_error)));
            assert_eq!(
                polls.load(Ordering::SeqCst),
                1,
                "stale future must not be polled again"
            );
            assert!(
                dropped.load(Ordering::SeqCst),
                "blocked send future must be dropped"
            );
        }
    }

    #[test]
    fn guarded_send_reports_maybe_transmitted_when_outer_gate_fails_after_poll() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        enum PostPollGateFault {
            ReturnNone,
            ReturnErr,
            InvokeTwice,
        }

        let mut cx = TaskContext::from_waker(std::task::Waker::noop());

        for fault in [
            PostPollGateFault::ReturnNone,
            PostPollGateFault::ReturnErr,
            PostPollGateFault::InvokeTwice,
        ] {
            let route = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false).unwrap();
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().to_path_buf());
            let binding = route_binding(&route, "synthetic-model");
            store.approve(None, binding.clone()).unwrap();
            let grant = store.capture(&binding).unwrap().unwrap();

            let dropped = Arc::new(AtomicBool::new(false));
            struct DropTracked(Arc<AtomicBool>);
            impl Future for DropTracked {
                type Output = Result<(), ()>;
                fn poll(self: Pin<&mut Self>, _cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
                    Poll::Pending
                }
            }
            impl Drop for DropTracked {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }

            let dropped_clone = Arc::clone(&dropped);
            let mut init: Option<Box<dyn FnOnce() -> DropTracked>> =
                Some(Box::new(move || DropTracked(dropped_clone)));
            let mut send_fut: Option<Pin<Box<DropTracked>>> = None;
            let transmitted = Cell::new(false);
            let mut proxy_fn = || false;

            let mut faulty_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| match fault {
                PostPollGateFault::ReturnNone => {
                    let _ = start();
                    None
                }
                PostPollGateFault::ReturnErr => {
                    let _ = start();
                    Some(Err(std::io::Error::other("post-poll outer gate error")))
                }
                PostPollGateFault::InvokeTwice => {
                    let _ = start();
                    Some(start())
                }
            };

            let mut admission = AdmissionContext {
                store: &store,
                binding: &binding,
                expected_grant: grant,
                outer_gate: &mut faulty_gate,
                proxy_configured: &mut proxy_fn,
                control: None,
                deadline: Some(Instant::now() + Duration::from_secs(5)),
            };

            let result = poll_guarded_send(
                &mut send_fut,
                &mut init,
                &mut cx,
                &mut admission,
                &transmitted,
            );
            assert_eq!(
                result,
                Poll::Ready(Err(GuardedSendError::Blocked {
                    reason: BlockedReason::OuterGateRejected,
                    maybe_transmitted: true,
                }))
            );
            assert!(
                dropped.load(Ordering::SeqCst),
                "post-poll fault must drop the initialized send future"
            );
        }
    }

    #[tokio::test]
    async fn guarded_send_rejects_redirect_without_following_and_does_not_retry_server_errors() {
        use axum::{http::StatusCode, routing::post};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_hits_clone = Arc::clone(&target_hits);
        let target_app = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let hits = Arc::clone(&target_hits_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::OK, "followed-redirect")
                }
            }),
        );
        let (target_origin, target_server) = spawn_router(target_app).await;
        let redirect_location = format!("{target_origin}/api/generate");

        let redirect_app = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let location = redirect_location.clone();
                async move {
                    (
                        StatusCode::FOUND,
                        [(axum::http::header::LOCATION, location)],
                        "",
                    )
                }
            }),
        );
        let (redirect_origin, redirect_server) = spawn_router(redirect_app).await;

        let route = QualifiedRoute::prepare_with(&redirect_origin, false).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().to_path_buf());
        let binding = route_binding(&route, "synthetic-model");
        store.approve(None, binding.clone()).unwrap();
        let grant = store.capture(&binding).unwrap().unwrap();
        let mut allow_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());

        assert_eq!(
            route
                .execute_guarded_with(
                    &store,
                    guarded_request(&binding, grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::RedirectRejected(302))
        );
        assert_eq!(
            target_hits.load(Ordering::SeqCst),
            0,
            "qualified client must never follow redirects"
        );

        let error_hits = Arc::new(AtomicUsize::new(0));
        let error_hits_clone = Arc::clone(&error_hits);
        let error_app = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let hits = Arc::clone(&error_hits_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
                }
            }),
        );
        let (error_origin, error_server) = spawn_router(error_app).await;
        let error_route = QualifiedRoute::prepare_with(&error_origin, false).unwrap();
        let error_binding = route_binding(&error_route, "synthetic-model");
        let snap = store.inspect().unwrap();
        store.approve(snap.revision, error_binding.clone()).unwrap();
        let error_grant = store.capture(&error_binding).unwrap().unwrap();

        assert_eq!(
            error_route
                .execute_guarded_with(
                    &store,
                    guarded_request(&error_binding, error_grant, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::HttpStatus(503))
        );
        assert_eq!(
            error_hits.load(Ordering::SeqCst),
            1,
            "qualified client must not retry failed requests"
        );

        target_server.abort();
        redirect_server.abort();
        error_server.abort();
    }

    #[tokio::test]
    async fn guarded_send_stops_and_discards_response_when_revoked_in_flight() {
        use axum::{http::StatusCode, routing::post};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        };

        // Case A: revoked while receiver holds response headers -> stopped before returning body
        let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let arrived_tx = Arc::new(Mutex::new(Some(arrived_tx)));
        let release_rx = Arc::new(Mutex::new(Some(release_rx)));
        let app_a = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let arrived_tx = Arc::clone(&arrived_tx);
                let release_rx = Arc::clone(&release_rx);
                async move {
                    let tx = arrived_tx.lock().unwrap().take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                    let rx = release_rx.lock().unwrap().take();
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    (StatusCode::OK, "SENTINEL_HEADERS_REVOKED")
                }
            }),
        );
        let (origin_a, server_a) = spawn_router(app_a).await;
        let route_a = QualifiedRoute::prepare_with(&origin_a, false).unwrap();
        let temp_a = tempfile::tempdir().unwrap();
        let store_a = Arc::new(Store::new(temp_a.path().to_path_buf()));
        let binding_a = route_binding(&route_a, "synthetic-model");
        let snap_a = store_a.approve(None, binding_a.clone()).unwrap();
        let grant_a = store_a.capture(&binding_a).unwrap().unwrap();

        let store_a_revoker = Arc::clone(&store_a);
        let revoker = tokio::spawn(async move {
            arrived_rx.await.unwrap();
            store_a_revoker.revoke_all(snap_a.revision).unwrap();
            let _ = release_tx.send(());
        });
        let mut allow_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
        let res_a = route_a
            .execute_guarded_with(
                &store_a,
                guarded_request(&binding_a, grant_a, "synthetic-model"),
                &mut allow_gate,
                || false,
            )
            .await;
        assert!(
            matches!(
                res_a,
                Err(GuardedSendError::Blocked {
                    reason: BlockedReason::GrantMissingOrStale,
                    maybe_transmitted: true,
                }) | Err(GuardedSendError::DiscardedAfterSend(
                    BlockedReason::GrantMissingOrStale
                ))
            ),
            "in-flight revocation before headers must not return response: {res_a:?}"
        );
        revoker.await.unwrap();
        server_a.abort();

        // Cases B-E: response headers already arrived from loopback receiver, then
        // authority / proxy / outer gate / cancellation changes before output is returned.
        let ok_app = axum::Router::new().route(
            "/api/generate",
            post(|| async { (StatusCode::OK, "SENTINEL_MUST_BE_DISCARDED") }),
        );
        let (origin_b, server_b) = spawn_router(ok_app).await;
        let route_b = QualifiedRoute::prepare_with(&origin_b, false).unwrap();

        enum PostSendInvalidation {
            RevokeGrant,
            ProxyAppears,
            OuterGateRejects,
            Cancelled,
            DeadlineExpired,
        }

        for (invalidation, expected_error) in [
            (
                PostSendInvalidation::RevokeGrant,
                GuardedSendError::DiscardedAfterSend(BlockedReason::GrantMissingOrStale),
            ),
            (
                PostSendInvalidation::ProxyAppears,
                GuardedSendError::DiscardedAfterSend(BlockedReason::ProxyUnqualified),
            ),
            (
                PostSendInvalidation::OuterGateRejects,
                GuardedSendError::DiscardedAfterSend(BlockedReason::OuterGateRejected),
            ),
            (
                PostSendInvalidation::Cancelled,
                GuardedSendError::DiscardedAfterSend(BlockedReason::Cancelled),
            ),
            (
                PostSendInvalidation::DeadlineExpired,
                GuardedSendError::Timeout,
            ),
        ] {
            let temp_b = tempfile::tempdir().unwrap();
            let store_b = Store::new(temp_b.path().to_path_buf());
            let binding_b = route_binding(&route_b, "synthetic-model");
            let snap_b = store_b.approve(None, binding_b.clone()).unwrap();
            let grant_b = store_b.capture(&binding_b).unwrap().unwrap();
            let gate_ok = Arc::new(AtomicBool::new(true));
            let gate_ok_ref = Arc::clone(&gate_ok);
            let mut gate_b = move |start: &mut dyn FnMut() -> std::io::Result<()>| {
                gate_ok_ref.load(Ordering::SeqCst).then(start)
            };
            let proxy_on = Arc::new(AtomicBool::new(false));
            let proxy_on_ref = Arc::clone(&proxy_on);
            let mut proxy_fn = move || proxy_on_ref.load(Ordering::SeqCst);
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let control = InferenceControl::new(
                std::time::Instant::now() + Duration::from_secs(5),
                Arc::clone(&cancel_flag),
            );
            let mut admission = AdmissionContext {
                store: &store_b,
                binding: &binding_b,
                expected_grant: grant_b,
                outer_gate: &mut gate_b,
                proxy_configured: &mut proxy_fn,
                control: Some(&control),
                deadline: Some(Instant::now() + Duration::from_secs(5)),
            };
            let transmitted = Cell::new(false);
            let req = route_b.make_request("synthetic-model", "prompt").unwrap();
            let response = route_b
                .send_guarded_request(req, &mut admission, &transmitted)
                .await
                .unwrap();
            assert!(transmitted.get());

            match invalidation {
                PostSendInvalidation::RevokeGrant => {
                    store_b.revoke_all(snap_b.revision).unwrap();
                }
                PostSendInvalidation::ProxyAppears => {
                    proxy_on.store(true, Ordering::SeqCst);
                }
                PostSendInvalidation::OuterGateRejects => {
                    gate_ok.store(false, Ordering::SeqCst);
                }
                PostSendInvalidation::Cancelled => {
                    cancel_flag.store(true, Ordering::SeqCst);
                }
                PostSendInvalidation::DeadlineExpired => {
                    admission.deadline = Some(
                        Instant::now()
                            .checked_sub(Duration::from_millis(1))
                            .unwrap_or_else(Instant::now),
                    );
                }
            }

            let res = finish_guarded_response(response, &mut admission).await;
            assert_eq!(res, Err(expected_error));
        }
        server_b.abort();
    }

    #[tokio::test]
    async fn guarded_send_enforces_output_cap_cancellation_and_timeout() {
        use axum::{body::Body, http::StatusCode, routing::post};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        };

        let mut allow_gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());

        // 1a. Oversized Content-Length body rejected
        let oversized_app = axum::Router::new().route(
            "/api/generate",
            post(|| async { (StatusCode::OK, vec![b'x'; MAX_RESPONSE_BYTES + 1]) }),
        );
        let (origin_big, server_big) = spawn_router(oversized_app).await;
        let route_big = QualifiedRoute::prepare_with(&origin_big, false).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().to_path_buf());
        let binding_big = route_binding(&route_big, "synthetic-model");
        let snap = store.approve(None, binding_big.clone()).unwrap();
        let grant_big = store.capture(&binding_big).unwrap().unwrap();
        assert_eq!(
            route_big
                .execute_guarded_with(
                    &store,
                    guarded_request(&binding_big, grant_big, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::OutputExceeded)
        );
        server_big.abort();

        // 1b. Oversized chunked/streaming body (no Content-Length) rejected
        let chunked_big_app = axum::Router::new().route(
            "/api/generate",
            post(|| async {
                let mut chunks = std::collections::VecDeque::from([
                    Ok::<axum::body::Bytes, std::io::Error>(axum::body::Bytes::from(vec![
                        b'a';
                        MAX_RESPONSE_BYTES
                    ])),
                    Ok(axum::body::Bytes::from_static(b"b")),
                ]);
                let stream =
                    futures_util::stream::poll_fn(move |_| Poll::Ready(chunks.pop_front()));
                (StatusCode::OK, Body::from_stream(stream))
            }),
        );
        let (origin_chunked, server_chunked) = spawn_router(chunked_big_app).await;
        let route_chunked = QualifiedRoute::prepare_with(&origin_chunked, false).unwrap();
        let binding_chunked = route_binding(&route_chunked, "synthetic-model");
        let snap = store
            .approve(snap.revision, binding_chunked.clone())
            .unwrap();
        let grant_chunked = store.capture(&binding_chunked).unwrap().unwrap();
        assert_eq!(
            route_chunked
                .execute_guarded_with(
                    &store,
                    guarded_request(&binding_chunked, grant_chunked, "synthetic-model"),
                    &mut allow_gate,
                    || false,
                )
                .await,
            Err(GuardedSendError::OutputExceeded)
        );
        server_chunked.abort();

        // 1c. Exact MAX_RESPONSE_BYTES boundary succeeds and Debug redacts body bytes
        let exact_app = axum::Router::new().route(
            "/api/generate",
            post(|| async {
                let mut payload = vec![b'z'; MAX_RESPONSE_BYTES];
                payload[..11].copy_from_slice(b"SECRET_BODY");
                (StatusCode::OK, payload)
            }),
        );
        let (origin_exact, server_exact) = spawn_router(exact_app).await;
        let route_exact = QualifiedRoute::prepare_with(&origin_exact, false).unwrap();
        let binding_exact = route_binding(&route_exact, "synthetic-model");
        let snap = store.approve(snap.revision, binding_exact.clone()).unwrap();
        let grant_exact = store.capture(&binding_exact).unwrap().unwrap();
        let exact_res = route_exact
            .execute_guarded_with(
                &store,
                guarded_request(&binding_exact, grant_exact, "synthetic-model"),
                &mut allow_gate,
                || false,
            )
            .await
            .unwrap();
        assert_eq!(exact_res.status, 200);
        assert_eq!(exact_res.body.len(), MAX_RESPONSE_BYTES);
        let debug_text = format!("{exact_res:?}");
        assert!(debug_text.contains("body_len: 65536"));
        assert!(!debug_text.contains("SECRET_BODY"));
        server_exact.abort();

        // 2. In-flight cancellation aborts promptly
        let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel::<()>();
        let arrived_tx = Arc::new(Mutex::new(Some(arrived_tx)));
        let hang_app = axum::Router::new().route(
            "/api/generate",
            post(move || {
                let arrived_tx = Arc::clone(&arrived_tx);
                async move {
                    let tx = arrived_tx.lock().unwrap().take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                    std::future::pending::<(StatusCode, &'static str)>().await
                }
            }),
        );
        let (origin_hang, server_hang) = spawn_router(hang_app).await;
        let route_hang = QualifiedRoute::prepare_with(&origin_hang, false).unwrap();
        let binding_hang = route_binding(&route_hang, "synthetic-model");
        store.approve(snap.revision, binding_hang.clone()).unwrap();
        let grant_hang = store.capture(&binding_hang).unwrap().unwrap();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let control = InferenceControl::new(
            std::time::Instant::now() + Duration::from_secs(5),
            Arc::clone(&cancel_flag),
        );
        let canceller = tokio::spawn(async move {
            arrived_rx.await.unwrap();
            cancel_flag.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let mut hang_req = guarded_request(&binding_hang, grant_hang, "synthetic-model");
        hang_req.control = Some(&control);
        let cancelled_res = route_hang
            .execute_guarded_with(&store, hang_req, &mut allow_gate, || false)
            .await;
        assert_eq!(
            cancelled_res,
            Err(GuardedSendError::Blocked {
                reason: BlockedReason::Cancelled,
                maybe_transmitted: true,
            })
        );
        canceller.await.unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "in-flight cancellation should stop promptly"
        );

        // 3. Timeout enforced
        let mut timeout_req = guarded_request(&binding_hang, grant_hang, "synthetic-model");
        timeout_req.timeout = Duration::from_millis(80);
        let timeout_res = route_hang
            .execute_guarded_with(&store, timeout_req, &mut allow_gate, || false)
            .await;
        assert_eq!(timeout_res, Err(GuardedSendError::Timeout));
        server_hang.abort();
    }
}
