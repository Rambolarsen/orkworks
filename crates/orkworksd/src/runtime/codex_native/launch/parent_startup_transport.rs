//! Test-gated, fixed parent-startup exchange on an already-owned child pipe.
//! Never compiled into the production runtime. Native use requires the opt-in packet.
use super::{NativeError, OwnedProcess};
use crate::taskmaster::{CodexParentStartup, UnverifiedParentStartupObservation};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scope {
    Startup,
    Turn,
}

const LIMIT: usize = 1024 * 1024;
pub(super) const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const STARTUP_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum InitializeStep {
    NotStarted,
    Started,
    RequestSent,
    ReplyValidated,
    InitializedSent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum StartupStep {
    Started,
    RequestSent,
    FrameReceived,
    ErrorEnvelope,
    // Serialize the existing step as a unit label. Only the synthetic-turn
    // receipt projects the separate, closed notification category.
    NotificationEnvelope(#[serde(skip)] StartupNotification),
    ReplyDecoded,
    ProviderVerified,
    RootProjected,
    ReplyValidated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum StartupNotification {
    ConfigWarning,
    GeneralWarning,
    DeprecationNotice,
    RemoteControlStatus,
    ThreadStarted,
    ThreadStatus,
    ErrorNotice,
    Unknown,
}

impl StartupStep {
    pub(super) fn notification_kind(self) -> Option<StartupNotification> {
        match self {
            Self::NotificationEnvelope(kind) => Some(kind),
            _ => None,
        }
    }
}

// Only inspect envelopes after strict decoding has failed. Neither shape can
// authorize a second read. Discard all peer-controlled values.
fn rejected_frame_step(bytes: &[u8]) -> StartupStep {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ErrorEnvelope {
        #[serde(rename = "id")]
        _id: u64,
        #[serde(rename = "error")]
        _error: IgnoredAny,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NotificationEnvelope {
        method: String,
        #[serde(rename = "params", default)]
        _params: Option<IgnoredAny>,
        #[serde(rename = "emittedAtMs", default)]
        _emitted_at_ms: Option<i64>,
    }
    // Serde also accepts positional arrays for structs. Only objects are envelopes.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return StartupStep::FrameReceived;
    }
    if serde_json::from_slice::<ErrorEnvelope>(bytes).is_ok() {
        StartupStep::ErrorEnvelope
    } else if let Ok(notification) = serde_json::from_slice::<NotificationEnvelope>(bytes) {
        StartupStep::NotificationEnvelope(match notification.method.as_str() {
            "configWarning" => StartupNotification::ConfigWarning,
            "warning" => StartupNotification::GeneralWarning,
            "deprecationNotice" => StartupNotification::DeprecationNotice,
            "remoteControl/status/changed" => StartupNotification::RemoteControlStatus,
            "thread/started" => StartupNotification::ThreadStarted,
            "thread/status/changed" => StartupNotification::ThreadStatus,
            "error" => StartupNotification::ErrorNotice,
            _ => StartupNotification::Unknown,
        })
    } else {
        StartupStep::FrameReceived
    }
}

#[test]
fn rejected_notification_categories_require_an_exact_envelope_and_method() {
    for (method, label) in [
        ("configWarning", "config-warning"),
        ("warning", "general-warning"),
        ("deprecationNotice", "deprecation-notice"),
        ("remoteControl/status/changed", "remote-control-status"),
        ("thread/started", "thread-started"),
        ("thread/status/changed", "thread-status"),
        ("error", "error-notice"),
        ("configWarning/SECRET", "unknown"),
        ("ConfigWarning", "unknown"),
    ] {
        let bytes =
            serde_json::to_vec(&json!({"method":method,"params":{"secret":"SECRET"}})).unwrap();
        let step = rejected_frame_step(&bytes);
        assert_eq!(json!(step), "notification-envelope");
        assert_eq!(json!(step.notification_kind()), label);
    }
    for frame in [
        r#"{"id":7,"method":"configWarning","params":{}}"#,
        r#"{"method":"warning","method":"configWarning"}"#,
        r#"{"method":"configWarning","extra":1}"#,
        r#"{"method":42}"#,
        r#"["configWarning",{}]"#,
    ] {
        assert_eq!(
            rejected_frame_step(frame.as_bytes()),
            StartupStep::FrameReceived
        );
    }
}

// The borrow pins the existing direct-child owner for the lifetime of its
// taken pipe handles. A matching reply is not native executable provenance.
pub(super) struct OwnedParentStartupTransport<'a> {
    owner: &'a OwnedProcess,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    step: InitializeStep,
}

impl<'a> OwnedParentStartupTransport<'a> {
    pub(super) fn take(owner: &'a mut OwnedProcess) -> Result<Self, NativeError> {
        if !owner.is_alive() {
            return Err(NativeError::Unavailable);
        }
        let child = owner.child.as_mut().ok_or(NativeError::Unavailable)?;
        if child.stdin.is_none() || child.stdout.is_none() {
            return Err(NativeError::Unavailable);
        }
        let input = child.stdin.take().ok_or(NativeError::Unavailable)?;
        let output = child.stdout.take().ok_or(NativeError::Unavailable)?;
        let input = ChildStdin::from_std(input).map_err(|_| NativeError::Unavailable)?;
        let output = ChildStdout::from_std(output).map_err(|_| NativeError::Unavailable)?;
        Ok(Self {
            owner,
            input,
            output: BufReader::new(output),
            step: InitializeStep::NotStarted,
        })
    }

    async fn send(&mut self, value: Value) -> Result<(), NativeError> {
        if !self.owner.is_alive() {
            return Err(NativeError::Unavailable);
        }
        let mut request = serde_json::to_vec(&value).map_err(|_| NativeError::Shape)?;
        if request.len() >= LIMIT {
            return Err(NativeError::Limit);
        }
        request.push(b'\n');
        self.input
            .write_all(&request)
            .await
            .map_err(|_| NativeError::Disconnected)?;
        self.input
            .flush()
            .await
            .map_err(|_| NativeError::Disconnected)
    }

    async fn receive<T: serde::de::DeserializeOwned>(
        &mut self,
        startup: Option<&mut StartupStep>,
    ) -> Result<T, NativeError> {
        let mut bytes = Vec::new();
        let mut bounded = (&mut self.output).take((LIMIT + 1) as u64);
        let size = bounded
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| NativeError::Disconnected)?;
        if size > LIMIT {
            return Err(NativeError::Limit);
        }
        if size == 0 {
            return Err(NativeError::Disconnected);
        }
        if bytes.last() != Some(&b'\n') {
            return Err(NativeError::Shape);
        }
        let decoded = serde_json::from_slice(&bytes);
        if let Some(step) = startup {
            *step = if decoded.is_ok() {
                StartupStep::ReplyDecoded
            } else {
                rejected_frame_step(&bytes)
            };
        }
        let reply = decoded.map_err(|_| NativeError::Shape)?;
        if !self.owner.is_alive() {
            return Err(NativeError::Unavailable);
        }
        Ok(reply)
    }

    pub(super) fn initialize_step(&self) -> InitializeStep {
        self.step
    }

    /// Fixed non-originating initialization for the qualification fixture.
    /// No generic method selection, callbacks or implicit login request.
    pub(super) async fn initialize_for_qualification(
        &mut self,
        codex_home: &str,
        scope: Scope,
    ) -> Result<(), NativeError> {
        if self.step != InitializeStep::NotStarted {
            return Err(NativeError::Shape);
        }
        self.step = InitializeStep::Started;
        tokio::time::timeout(INITIALIZE_TIMEOUT, async {
            // Account limits have no thread ID. Keep thread token usage subscribed.
            let excluded: &[&str] = match scope {
                Scope::Startup => &["remoteControl/status/changed"],
                Scope::Turn => &["remoteControl/status/changed", "account/rateLimits/updated"],
            };
            self.send(json!({
                "id": 1,
                "method": "initialize",
                "params": {
                    "clientInfo": {"name": "codex_app_server_daemon", "version": "0.0.1"},
                    "capabilities": {
                        "experimentalApi": false,
                        "optOutNotificationMethods": excluded
                    }
                }
            }))
            .await?;
            self.step = InitializeStep::RequestSent;
            let reply: InitReply = self.receive(None).await?;
            let r = reply.result;
            if reply.id != 1
                || r.codex_home != codex_home
                || r.platform_os != "macos"
                || r.platform_family != "unix"
                || r.user_agent.len() > 512
                || !r.user_agent.contains("0.173.0")
            {
                return Err(NativeError::Shape);
            }
            self.step = InitializeStep::ReplyValidated;
            self.send(json!({"method":"initialized"})).await?;
            self.step = InitializeStep::InitializedSent;
            Ok(())
        })
        .await
        .map_err(|_| NativeError::Timeout)?
    }

    /// Pre-initialized model-free peer path retained for the existing tests.
    pub(super) async fn exchange(
        mut self,
        transaction: CodexParentStartup,
    ) -> Result<UnverifiedParentStartupObservation, NativeError> {
        self.exchange_checked(transaction, false, &mut StartupStep::Started)
            .await
    }

    /// The qualification path additionally requires the fixed local provider
    /// on the returned startup and thread metadata. It still proves no origin.
    pub(super) async fn exchange_for_qualification(
        self,
        transaction: CodexParentStartup,
        step: &mut StartupStep,
    ) -> Result<UnverifiedParentStartupObservation, NativeError> {
        self.start_retaining_pipes(transaction, step)
            .await
            .map(|(matched, _)| matched)
    }

    pub(super) async fn start_retaining_pipes(
        mut self,
        transaction: CodexParentStartup,
        step: &mut StartupStep,
    ) -> Result<(UnverifiedParentStartupObservation, Self), NativeError> {
        if self.step != InitializeStep::InitializedSent || transaction.request_id() == 1 {
            return Err(NativeError::Shape);
        }
        let matched = self.exchange_checked(transaction, true, step).await?;
        Ok((matched, self))
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn into_turn_pipes(self) -> (ChildStdin, BufReader<ChildStdout>) {
        (self.input, self.output)
    }

    async fn exchange_checked(
        &mut self,
        transaction: CodexParentStartup,
        require_provider: bool,
        step: &mut StartupStep,
    ) -> Result<UnverifiedParentStartupObservation, NativeError> {
        tokio::time::timeout(STARTUP_TIMEOUT, async {
            self.send(json!({"id": transaction.request_id(), "method":"thread/start", "params":transaction.request_params()})).await?;
            *step = StartupStep::RequestSent;
            let reply: Reply = self.receive(Some(step)).await?;
            if require_provider && (reply.result.model_provider.as_deref() != Some("ork610-local") || reply.result.thread.model_provider.as_deref() != Some("ork610-local")) {
                return Err(NativeError::Shape);
            }
            if require_provider {
                *step = StartupStep::ProviderVerified;
            }
            let projected = reply.project(transaction.source_binding())?;
            *step = StartupStep::RootProjected;
            let observation = transaction.finish(&projected).map_err(|_| NativeError::Shape)?;
            *step = StartupStep::ReplyValidated;
            Ok(observation)
        }).await.map_err(|_| NativeError::Timeout)?
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InitReply {
    id: u64,
    result: InitResult,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InitResult {
    codex_home: String,
    platform_os: String,
    platform_family: String,
    user_agent: String,
}

// Closed outer envelope rejects callbacks, RPC errors and duplicate IDs.
// Typed selected fields reject duplicate critical keys; unrelated native
// result fields are ignored, not retained or treated as verified observations.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    id: u64,
    result: StartupSubset,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartupSubset {
    approval_policy: String,
    sandbox: SandboxSubset,
    model: String,
    model_provider: Option<String>,
    cwd: String,
    thread: ThreadSubset,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SandboxSubset {
    #[serde(rename = "type")]
    kind: String,
    network_access: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadSubset {
    id: String,
    session_id: String,
    cli_version: String,
    model_provider: Option<String>,
    cwd: String,
    parent_thread_id: Value,
    forked_from_id: Value,
    preview: String,
    turns: Vec<IgnoredAny>,
}

impl Reply {
    fn project(self, source: &Value) -> Result<Value, NativeError> {
        let s = self.result;
        let t = s.thread;
        if !t.preview.is_empty()
            || !t.turns.is_empty()
            || !t.parent_thread_id.is_null()
            || !t.forked_from_id.is_null()
        {
            return Err(NativeError::Shape);
        }
        Ok(json!({
            "id": self.id,
            "sourceBinding": source,
            "startup": {
                "approvalPolicy": s.approval_policy,
                "sandbox": {"type": s.sandbox.kind, "networkAccess": s.sandbox.network_access},
                "model": s.model,
            },
            "cwd": s.cwd,
            "thread": {
                "id": t.id, "sessionId": t.session_id, "cliVersion": t.cli_version,
                "cwd": t.cwd, "parentThreadId": null, "forkedFromId": null, "turns": [],
            },
        }))
    }
}
