//! Test-gated, fixed parent-startup exchange on an already-owned child pipe.
//! Never compiled into the production runtime. The owner is a local fake peer.
use super::{NativeError, OwnedProcess};
use crate::taskmaster::{CodexParentStartup, UnverifiedParentStartupObservation};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

const LIMIT: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

// The borrow pins the existing direct-child owner for the lifetime of its
// taken pipe handles. A matching reply is not native executable provenance.
pub(super) struct OwnedParentStartupTransport<'a> {
    owner: &'a OwnedProcess,
    input: ChildStdin,
    output: ChildStdout,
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
            output,
        })
    }

    /// Exactly one parent-startup request on an already-initialized fixture
    /// channel; this API cannot initialize, retry, submit a turn or answer a
    /// callback. It retains no raw request or reply after the exchange.
    pub(super) async fn exchange(
        self,
        transaction: CodexParentStartup,
    ) -> Result<UnverifiedParentStartupObservation, NativeError> {
        let Self {
            owner,
            mut input,
            output,
        } = self;
        if !owner.is_alive() {
            return Err(NativeError::Unavailable);
        }
        let mut request = serde_json::to_vec(&json!({
            "id": transaction.request_id(),
            "method": "thread/start",
            "params": transaction.request_params(),
        }))
        .map_err(|_| NativeError::Shape)?;
        if request.len() >= LIMIT {
            return Err(NativeError::Limit);
        }
        request.push(b'\n');
        tokio::time::timeout(TIMEOUT, async {
            input
                .write_all(&request)
                .await
                .map_err(|_| NativeError::Disconnected)?;
            input.flush().await.map_err(|_| NativeError::Disconnected)?;
            drop(request);
            let mut bytes = Vec::new();
            let mut bounded = BufReader::new(output).take((LIMIT + 1) as u64);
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
            let reply: Reply = serde_json::from_slice(&bytes).map_err(|_| NativeError::Shape)?;
            drop(bytes);
            if !owner.is_alive() {
                return Err(NativeError::Unavailable);
            }
            let projected = reply.project(transaction.source_binding())?;
            transaction
                .finish(&projected)
                .map_err(|_| NativeError::Shape)
        })
        .await
        .map_err(|_| NativeError::Timeout)?
    }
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
