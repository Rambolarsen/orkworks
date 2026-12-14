//! Read-only Codex account exchange. The quota observation contains no account data.
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const MAX_RESPONSE_BYTES: u64 = 512 * 1024;
const MAX_FRAMES: usize = 96;

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuotaWindow {
    pub(super) bucket: String,
    pub(super) remaining_percent: f64,
    pub(super) minutes: Option<u64>,
    pub(super) resets_at: Option<i64>,
}

#[derive(PartialEq, Eq)]
pub(super) struct AccountScope<'a> {
    workspace_id: &'a str,
    session_id: &'a str,
}

pub(super) fn account_scope<'a>(
    account: &'a Value,
    sessions: &'a Value,
) -> Option<AccountScope<'a>> {
    if account["account"]["type"] != "chatgpt"
        || account["workspaceRouting"]["backendOrigin"] != "https://chatgpt.com"
    {
        return None;
    }
    let workspace_id = account["workspaceRouting"]["chatgptAccountId"].as_str()?;
    let session_id = sessions["activeSessionId"].as_str()?;
    let mut active = sessions["sessions"]
        .as_array()?
        .iter()
        .filter(|row| row["isActive"] == true);
    let selected = active.next()?;
    if active.next().is_some()
        || workspace_id.is_empty()
        || session_id.is_empty()
        || selected["sessionId"].as_str() != Some(session_id)
        || selected["selectedWorkspaceAccountId"].as_str() != Some(workspace_id)
    {
        return None;
    }
    Some(AccountScope {
        workspace_id,
        session_id,
    })
}

pub(super) fn quota_windows(result: &Value) -> Vec<QuotaWindow> {
    let legacy = &result["rateLimits"];
    let buckets: Vec<(&str, &Value)> = match result["rateLimitsByLimitId"].as_object() {
        Some(map) => map.iter().map(|(id, value)| (id.as_str(), value)).collect(),
        None => legacy["limitId"]
            .as_str()
            .into_iter()
            .map(|id| (id, legacy))
            .collect(),
    };
    buckets
        .into_iter()
        .filter(|(id, bucket)| {
            !id.is_empty()
                && id.len() <= 80
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
                && bucket["limitId"].as_str() == Some(id)
        })
        .flat_map(|(id, bucket)| {
            ["primary", "secondary"]
                .into_iter()
                .filter_map(move |name| {
                    let window = &bucket[name];
                    let used = window["usedPercent"].as_f64()?;
                    if !(0.0..=100.0).contains(&used) {
                        return None;
                    }
                    Some(QuotaWindow {
                        bucket: id.into(),
                        remaining_percent: 100.0 - used,
                        minutes: window["windowDurationMins"]
                            .as_u64()
                            .filter(|minutes| *minutes > 0),
                        resets_at: window["resetsAt"].as_i64().filter(|seconds| {
                            *seconds > 0 && chrono::DateTime::from_timestamp(*seconds, 0).is_some()
                        }),
                    })
                })
        })
        .collect()
}

struct Client<R, W> {
    reader: BufReader<R>,
    writer: W,
    remaining_frames: usize,
    remaining_bytes: u64,
    account_changed: bool,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Client<R, W> {
    async fn send(&mut self, frame: Value) -> Option<()> {
        let mut bytes = serde_json::to_vec(&frame).ok()?;
        bytes.push(b'\n');
        self.writer.write_all(&bytes).await.ok()?;
        self.writer.flush().await.ok()
    }

    async fn call(&mut self, id: u64, method: &str, params: Option<Value>) -> Option<Value> {
        let mut frame = json!({"id": id, "method": method});
        if let Some(params) = params {
            frame["params"] = params;
        }
        self.send(frame).await?;
        while self.remaining_frames > 0 && self.remaining_bytes > 0 {
            let mut bytes = Vec::new();
            let size = (&mut self.reader)
                .take(self.remaining_bytes)
                .read_until(b'\n', &mut bytes)
                .await
                .ok()?;
            self.remaining_frames -= 1;
            self.remaining_bytes -= size as u64;
            if bytes.last() != Some(&b'\n') {
                return None;
            }
            let reply: Value = serde_json::from_slice(&bytes).ok()?;
            if reply.get("id").is_none() {
                self.account_changed |= reply["method"] == "account/updated";
                continue;
            }
            if reply["id"] != id || reply.get("method").is_some() || reply.get("error").is_some() {
                return None;
            }
            return reply.get("result").cloned();
        }
        None
    }
}

pub(super) async fn fetch_windows(
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin,
) -> Option<Vec<QuotaWindow>> {
    let mut client = Client {
        reader: BufReader::new(reader),
        writer,
        remaining_frames: MAX_FRAMES,
        remaining_bytes: MAX_RESPONSE_BYTES,
        account_changed: false,
    };
    client.call(1, "initialize", Some(json!({
        "clientInfo": {"name": "orkworks_quota", "title": "OrkWorks", "version": env!("CARGO_PKG_VERSION")},
        "capabilities": {"experimentalApi": true}
    }))).await?;
    client.send(json!({"method": "initialized"})).await?;
    let account_params = || Some(json!({"refreshToken": false}));
    let sessions_params = || Some(json!({"refreshWorkspaceMetadata": false}));
    let account = client.call(2, "account/read", account_params()).await?;
    let sessions = client
        .call(3, "accountSession/list", sessions_params())
        .await?;
    let scope = account_scope(&account, &sessions)?;
    client.account_changed = false;
    let result = client.call(4, "account/rateLimits/read", None).await?;
    let after_account = client.call(5, "account/read", account_params()).await?;
    let after_sessions = client
        .call(6, "accountSession/list", sessions_params())
        .await?;
    if client.account_changed
        || account_scope(&after_account, &after_sessions)? != scope
        || result["accountId"].as_str() != Some(scope.workspace_id)
    {
        return None;
    }
    let windows = quota_windows(&result);
    (!windows.is_empty()).then_some(windows)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) async fn read_installed_allowance() -> Option<Vec<QuotaWindow>> {
    use super::{canonical_binary, resolve, ExecutableIdentity, OwnedProcess};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let executable = resolve("codex")?;
    if !canonical_binary(&executable) {
        return None;
    }
    let identity = ExecutableIdentity::read(&executable)?;
    let version = crate::harness::detect::probe_tool_version(&executable).await?;
    if !version
        .lines()
        .any(|line| line.trim() == "codex-cli 0.177.4")
        || ExecutableIdentity::read(&executable)? != identity
    {
        return None;
    }

    let directory = tempfile::tempdir().ok()?;
    let mut command = Command::new(&executable);
    command
        .args(["app-server", "--stdio", "--strict-config"])
        .current_dir(directory.path())
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in ["HOME", "PATH", "CODEX_HOME", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let owner = OwnedProcess::spawn(command).ok()?;
    let windows = read_owned_allowance(owner, Duration::from_secs(18)).await?;
    if ExecutableIdentity::read(&executable)? != identity || resolve("codex")? != executable {
        return None;
    }
    Some(windows)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) async fn read_owned_allowance(
    mut owner: super::OwnedProcess,
    timeout: std::time::Duration,
) -> Option<Vec<QuotaWindow>> {
    use tokio::process::{ChildStdin, ChildStdout};

    let child = owner.child.as_mut()?;
    let input = ChildStdin::from_std(child.stdin.take()?).ok()?;
    let output = ChildStdout::from_std(child.stdout.take()?).ok()?;
    let result = tokio::time::timeout(timeout, fetch_windows(output, input)).await;
    owner.shutdown().await;
    result.ok().flatten()
}
