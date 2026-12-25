//! Read-only GitHub Copilot CLI account quota reader over headless stdio JSON-RPC.
//! Quota observations contain only validated buckets, percentages, unlimited flags,
//! and reset timestamps, plus a private comparison key for verified accounts.
//! No account identifiers, tokens, or raw RPC responses leave the exchange.
use crate::runtime::quota::{parse_rfc3339_timestamp, AccountKey, QuotaObservation, QuotaWindow};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const MAX_RESPONSE_BYTES: u64 = 512 * 1024;
const MAX_FRAMES: usize = 32;
const MAX_HEADER_LINES: usize = 32;
const METHOD_NOT_FOUND: i64 = -32601;

fn valid_snapshot_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 80
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn format_bucket_label(key: &str) -> String {
    match key {
        "premium_interactions" => "Premium interactions".into(),
        "chat" => "Chat".into(),
        "completions" => "Completions".into(),
        other => {
            let spaced = other.replace(['_', '-'], " ");
            let trimmed = spaced.trim();
            let mut chars = trimmed.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

fn unique_github_account_id(result: &Value) -> Option<String> {
    // Current CLI versions return the list directly; accept the older wrapped
    // response as well. Both representations require a single native account.
    let accounts = result
        .as_array()
        .or_else(|| result["accounts"].as_array())?;
    let mut matching = accounts.iter().filter_map(|account| {
        if account["kind"].as_str() != Some("gitHub") {
            return None;
        }
        let host = account["host"].as_str()?;
        if !matches!(host, "https://github.com" | "github.com") {
            return None;
        }
        let id = account["accountId"].as_str()?;
        (!id.is_empty()).then(|| id.to_string())
    });
    let first = matching.next()?;
    if matching.next().is_some() || accounts.len() != 1 {
        return None;
    }
    Some(first)
}

pub(crate) fn parse_copilot_quota_snapshots(result: &Value) -> Option<Vec<QuotaWindow>> {
    let snapshots = result["quotaSnapshots"].as_object()?;
    let mut windows = Vec::new();
    for (key, snapshot) in snapshots {
        if !valid_snapshot_key(key) {
            continue;
        }
        let bucket = format_bucket_label(key);
        if bucket.is_empty() {
            continue;
        }
        if snapshot["isUnlimitedEntitlement"].as_bool() == Some(true) {
            windows.push(QuotaWindow {
                bucket,
                remaining_percent: 100.0,
                minutes: None,
                resets_at: None,
                unlimited: Some(true),
            });
            continue;
        }
        let Some(remaining_percent) = snapshot["remainingPercentage"].as_f64() else {
            continue;
        };
        if !remaining_percent.is_finite() || !(0.0..=100.0).contains(&remaining_percent) {
            continue;
        }
        let resets_at = snapshot["resetDate"]
            .as_str()
            .and_then(parse_rfc3339_timestamp);
        windows.push(QuotaWindow {
            bucket,
            remaining_percent,
            minutes: None,
            resets_at,
            unlimited: None,
        });
    }
    if windows.is_empty() {
        return None;
    }
    windows.sort_by(|a, b| {
        a.unlimited
            .unwrap_or(false)
            .cmp(&b.unlimited.unwrap_or(false))
            .then_with(|| a.bucket.cmp(&b.bucket))
    });
    Some(windows)
}

enum RpcReply {
    Ok(Value),
    Error(Option<i64>),
}

struct Client<R, W> {
    reader: BufReader<R>,
    writer: W,
    remaining_frames: usize,
    remaining_bytes: u64,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Client<R, W> {
    async fn send(&mut self, frame: Value) -> Option<()> {
        let body = serde_json::to_vec(&frame).ok()?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.writer.write_all(header.as_bytes()).await.ok()?;
        self.writer.write_all(&body).await.ok()?;
        self.writer.flush().await.ok()
    }

    async fn read_frame(&mut self) -> Option<Value> {
        if self.remaining_frames == 0 || self.remaining_bytes == 0 {
            return None;
        }
        self.remaining_frames -= 1;
        let mut content_length: Option<u64> = None;
        let mut saw_blank_line = false;
        for _ in 0..MAX_HEADER_LINES {
            let mut line = Vec::new();
            let size = (&mut self.reader)
                .take(self.remaining_bytes)
                .read_until(b'\n', &mut line)
                .await
                .ok()?;
            if size == 0 {
                return None;
            }
            self.remaining_bytes -= size as u64;
            if line == b"\r\n" || line == b"\n" {
                saw_blank_line = true;
                break;
            }
            let text = std::str::from_utf8(&line).ok()?;
            let (name, value) = text.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                if content_length.is_some() {
                    return None;
                }
                content_length = Some(value.trim().parse::<u64>().ok()?);
            }
        }
        if !saw_blank_line {
            return None;
        }
        let len = content_length?;
        if len == 0 || len > self.remaining_bytes {
            return None;
        }
        let mut body = vec![0u8; len as usize];
        self.reader.read_exact(&mut body).await.ok()?;
        self.remaining_bytes -= len;
        serde_json::from_slice(&body).ok()
    }

    async fn call(&mut self, id: u64, method: &str, params: Value) -> Option<RpcReply> {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .await?;
        while self.remaining_frames > 0 && self.remaining_bytes > 0 {
            let reply = self.read_frame().await?;
            if reply.get("id").is_none() {
                continue;
            }
            if reply["id"] != id || reply.get("method").is_some() {
                return None;
            }
            if let Some(error) = reply.get("error") {
                let code = error["code"].as_i64()?;
                if reply.get("result").is_some()
                    || !error["message"].is_string()
                    || (code == -32603 && reply["jsonrpc"] != "2.0")
                {
                    return None;
                }
                return Some(RpcReply::Error(Some(code)));
            }
            return reply.get("result").cloned().map(RpcReply::Ok);
        }
        None
    }
}

async fn fetch_observation(
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin,
) -> Option<QuotaObservation> {
    let mut client = Client {
        reader: BufReader::new(reader),
        writer,
        remaining_frames: MAX_FRAMES,
        remaining_bytes: MAX_RESPONSE_BYTES,
    };
    match client.call(1, "account.list", json!({})).await? {
        RpcReply::Ok(accounts_before) => {
            let account_id = unique_github_account_id(&accounts_before)?;
            let quota = client
                .call(2, "account.getQuota", json!({ "accountId": account_id }))
                .await?;
            if matches!(&quota, RpcReply::Error(code) if *code != Some(-32603)) {
                return None;
            }
            let RpcReply::Ok(accounts_after) = client.call(3, "account.list", json!({})).await?
            else {
                return None;
            };
            if unique_github_account_id(&accounts_after).as_deref() != Some(account_id.as_str()) {
                return None;
            }
            let key = AccountKey::derive("copilot", &[&account_id]);
            match quota {
                RpcReply::Ok(result) => Some(QuotaObservation::fresh(
                    key,
                    parse_copilot_quota_snapshots(&result)?,
                )),
                RpcReply::Error(_) => QuotaObservation::verified_failure(key),
            }
        }
        RpcReply::Error(Some(METHOD_NOT_FOUND)) => {
            let RpcReply::Ok(quota) = client.call(2, "account.getQuota", json!({})).await? else {
                return None;
            };
            Some(QuotaObservation::fresh(
                None,
                parse_copilot_quota_snapshots(&quota)?,
            ))
        }
        RpcReply::Error(_) => None,
    }
}

#[cfg(test)]
async fn fetch_windows(
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin,
) -> Option<Vec<QuotaWindow>> {
    fetch_observation(reader, writer).await?.windows
}

#[cfg(any(unix, windows))]
mod native_spawn {
    use super::*;
    use crate::runtime::codex_native::ExecutableIdentity;
    #[cfg(unix)]
    use crate::runtime::codex_native::OwnedProcess;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    #[cfg(unix)]
    use tokio::process::{ChildStdin, ChildStdout};

    #[cfg(unix)]
    pub(super) async fn read_owned(
        mut owner: OwnedProcess,
        timeout: Duration,
    ) -> Option<QuotaObservation> {
        let (stdin, stdout) = owner.take_stdio()?;
        let input = ChildStdin::from_std(stdin).ok()?;
        let output = ChildStdout::from_std(stdout).ok()?;
        let result = tokio::time::timeout(timeout, fetch_observation(output, input)).await;
        owner.shutdown().await;
        result.ok().flatten()
    }

    pub(super) async fn read_installed() -> Option<QuotaObservation> {
        let detected = crate::harness::detect::probe_installed_tool("copilot")?.executable;
        let executable = std::path::absolute(&detected).ok()?;
        let identity = ExecutableIdentity::read(&executable)?;
        let directory = tempfile::tempdir().ok()?;
        let mut command = Command::new(&executable);
        command
            .args(["--headless", "--stdio", "--log-level", "none", "--log-dir"])
            .arg(directory.path())
            .arg("--no-auto-update")
            .current_dir(directory.path())
            .env_clear()
            .env("XDG_CACHE_HOME", directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in ["HOME", "PATH", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(unix)]
        let windows = {
            let owner = OwnedProcess::spawn(command).ok()?;
            read_owned(owner, Duration::from_secs(18)).await?
        };
        #[cfg(windows)]
        let windows = {
            use crate::runtime::quota::windows_process;
            windows_process::inherit_windows_environment(&mut command);
            windows_process::exchange(command, Duration::from_secs(18), fetch_observation).await?
        };
        if ExecutableIdentity::read(&executable)? != identity {
            return None;
        }
        Some(windows.bind_executable(&executable, &identity.key()))
    }
}

#[cfg(any(unix, windows))]
pub(crate) async fn read_copilot_allowance() -> Option<QuotaObservation> {
    native_spawn::read_installed().await
}

#[cfg(not(any(unix, windows)))]
pub(crate) async fn read_copilot_allowance() -> Option<QuotaObservation> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_quota_result() -> Value {
        json!({
            "quotaSnapshots": {
                "chat": {
                    "isUnlimitedEntitlement": true,
                    "remainingPercentage": 100
                },
                "completions": {
                    "isUnlimitedEntitlement": true,
                    "remainingPercentage": 100
                },
                "premium_interactions": {
                    "isUnlimitedEntitlement": false,
                    "remainingPercentage": 39.7,
                    "resetDate": "2027-01-01T00:00:00.000Z"
                }
            }
        })
    }

    async fn write_frame(writer: &mut (impl AsyncWrite + Unpin), value: &Value) {
        let body = serde_json::to_vec(value).unwrap();
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        writer.write_all(header.as_bytes()).await.unwrap();
        writer.write_all(&body).await.unwrap();
        writer.flush().await.unwrap();
    }

    async fn read_frame(reader: &mut BufReader<impl AsyncRead + Unpin>) -> Option<Value> {
        let mut len = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await.ok()? == 0 {
                return None;
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse::<usize>().ok();
                }
            }
        }
        let mut body = vec![0u8; len?];
        reader.read_exact(&mut body).await.ok()?;
        serde_json::from_slice(&body).ok()
    }

    #[test]
    fn parses_copilot_snapshots_with_counted_buckets_first() {
        let windows = parse_copilot_quota_snapshots(&sample_quota_result()).unwrap();
        assert_eq!(
            windows,
            vec![
                QuotaWindow {
                    bucket: "Premium interactions".into(),
                    remaining_percent: 39.7,
                    minutes: None,
                    resets_at: Some(
                        chrono::DateTime::parse_from_rfc3339("2027-01-01T00:00:00.000Z")
                            .unwrap()
                            .timestamp()
                    ),
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Chat".into(),
                    remaining_percent: 100.0,
                    minutes: None,
                    resets_at: None,
                    unlimited: Some(true),
                },
                QuotaWindow {
                    bucket: "Completions".into(),
                    remaining_percent: 100.0,
                    minutes: None,
                    resets_at: None,
                    unlimited: Some(true),
                },
            ]
        );
    }

    #[test]
    fn rejects_invalid_or_empty_copilot_snapshots() {
        assert_eq!(parse_copilot_quota_snapshots(&json!({})), None);
        assert_eq!(
            parse_copilot_quota_snapshots(&json!({
                "quotaSnapshots": {
                    "bad key!": { "isUnlimitedEntitlement": false, "remainingPercentage": 50 },
                    "___": { "isUnlimitedEntitlement": false, "remainingPercentage": 50 },
                    "out_of_range": { "isUnlimitedEntitlement": false, "remainingPercentage": 101 }
                }
            })),
            None
        );
    }

    #[tokio::test]
    async fn binds_unique_github_account_before_and_after_quota_read() {
        let account = json!({
            "accountId": "acct-1",
            "kind": "gitHub",
            "host": "https://github.com",
            "login": "octocat"
        });
        for account_list in [json!([account.clone()]), json!({"accounts": [account]})] {
            let (client, server) = tokio::io::duplex(8192);
            let (cr, cw) = tokio::io::split(client);
            let (sr, mut sw) = tokio::io::split(server);
            let peer = async {
                let mut reader = BufReader::new(sr);
                let req1 = read_frame(&mut reader).await.unwrap();
                assert_eq!(req1["method"], "account.list");
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 1, "result": account_list}),
                )
                .await;

                let req2 = read_frame(&mut reader).await.unwrap();
                assert_eq!(req2["method"], "account.getQuota");
                assert_eq!(req2["params"], json!({"accountId": "acct-1"}));
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 2, "result": sample_quota_result()}),
                )
                .await;

                let req3 = read_frame(&mut reader).await.unwrap();
                assert_eq!(req3["method"], "account.list");
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 3, "result": account_list}),
                )
                .await;
            };
            let (windows, ()) = tokio::join!(fetch_windows(cr, cw), peer);
            assert_eq!(windows.unwrap().len(), 3);
        }
    }

    #[tokio::test]
    async fn quota_internal_error_requires_the_same_verified_github_account() {
        for after_id in ["acct-1", "acct-2"] {
            let (client, server) = tokio::io::duplex(8192);
            let (cr, cw) = tokio::io::split(client);
            let (sr, mut sw) = tokio::io::split(server);
            let peer = async {
                let mut reader = BufReader::new(sr);
                let accounts = |id: &str| json!([{"accountId": id, "kind": "gitHub", "host": "https://github.com"}]);
                let request = read_frame(&mut reader).await.unwrap();
                assert_eq!(request["method"], "account.list");
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 1, "result": accounts("acct-1")}),
                )
                .await;
                let request = read_frame(&mut reader).await.unwrap();
                assert_eq!(request["params"], json!({"accountId": "acct-1"}));
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32603, "message": "synthetic quota error"}}),
                )
                .await;
                let request = read_frame(&mut reader).await.unwrap();
                assert_eq!(request["method"], "account.list");
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 3, "result": accounts(after_id)}),
                )
                .await;
            };
            let (result, ()) = tokio::join!(fetch_observation(cr, cw), peer);
            if after_id == "acct-1" {
                let observation = result.unwrap();
                assert!(observation.windows.is_none());
                assert!(observation.account.is_some());
                assert!(observation.account == AccountKey::derive("copilot", &["acct-1"]));
            } else {
                assert!(result.is_none());
            }
        }
    }

    #[tokio::test]
    async fn malformed_or_non_internal_quota_errors_never_qualify_for_stale_reading() {
        let error = json!({"code": -32603, "message": "synthetic quota error"});
        for response in [
            json!({"id": 2, "error": error}),
            json!({"jsonrpc": "1.0", "id": 2, "error": error}),
            json!({"jsonrpc": "2.0", "id": 2, "error": error, "result": {}}),
            json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32603}}),
            json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32602, "message": "invalid params"}}),
        ] {
            let (client, server) = tokio::io::duplex(8192);
            let (cr, cw) = tokio::io::split(client);
            let (sr, mut sw) = tokio::io::split(server);
            let peer = async {
                let mut reader = BufReader::new(sr);
                let _ = read_frame(&mut reader).await.unwrap();
                write_frame(
                    &mut sw,
                    &json!({"jsonrpc": "2.0", "id": 1, "result": [
                        {"accountId": "acct-1", "kind": "gitHub", "host": "https://github.com"}
                    ]}),
                )
                .await;
                let _ = read_frame(&mut reader).await.unwrap();
                write_frame(&mut sw, &response).await;
                assert!(
                    read_frame(&mut reader).await.is_none(),
                    "invalid error must not trigger a same-account recheck"
                );
            };
            let (observation, ()) = tokio::join!(fetch_observation(cr, cw), peer);
            assert!(observation.is_none());
        }
    }

    #[test]
    fn rejects_empty_ambiguous_and_unverified_account_lists() {
        let account =
            json!({"accountId": "acct-1", "kind": "gitHub", "host": "https://github.com"});
        for accounts in [
            json!([]),
            json!([account.clone(), account]),
            json!([{"accountId": "acct-1", "kind": "gitHub", "host": "https://example.com"}]),
            json!([{"accountId": "", "kind": "gitHub", "host": "https://github.com"}]),
            json!([{"accountId": "acct-1", "kind": "other", "host": "https://github.com"}]),
        ] {
            assert_eq!(unique_github_account_id(&accounts), None);
            assert_eq!(
                unique_github_account_id(&json!({"accounts": accounts})),
                None
            );
        }
    }

    #[tokio::test]
    async fn rejects_changed_account_between_reads() {
        let (client, server) = tokio::io::duplex(8192);
        let (cr, cw) = tokio::io::split(client);
        let (sr, mut sw) = tokio::io::split(server);
        let peer = async {
            let mut reader = BufReader::new(sr);
            let _ = read_frame(&mut reader).await.unwrap();
            write_frame(
                &mut sw,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": { "accounts": [{ "accountId": "acct-1", "kind": "gitHub", "host": "https://github.com" }] }
                }),
            )
            .await;
            let _ = read_frame(&mut reader).await.unwrap();
            write_frame(
                &mut sw,
                &json!({"jsonrpc": "2.0", "id": 2, "result": sample_quota_result()}),
            )
            .await;
            let _ = read_frame(&mut reader).await.unwrap();
            write_frame(
                &mut sw,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "result": [{ "accountId": "acct-2", "kind": "gitHub", "host": "https://github.com" }]
                }),
            )
            .await;
        };
        let (windows, ()) = tokio::join!(fetch_windows(cr, cw), peer);
        assert_eq!(windows, None);
    }

    #[tokio::test]
    async fn falls_back_when_account_list_method_is_not_found() {
        let (client, server) = tokio::io::duplex(8192);
        let (cr, cw) = tokio::io::split(client);
        let (sr, mut sw) = tokio::io::split(server);
        let peer = async {
            let mut reader = BufReader::new(sr);
            let req1 = read_frame(&mut reader).await.unwrap();
            assert_eq!(req1["method"], "account.list");
            write_frame(
                &mut sw,
                &json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32601, "message": "Unhandled method account.list"}}),
            )
            .await;
            let req2 = read_frame(&mut reader).await.unwrap();
            assert_eq!(req2["method"], "account.getQuota");
            assert_eq!(req2["params"], json!({}));
            write_frame(
                &mut sw,
                &json!({"jsonrpc": "2.0", "id": 2, "result": sample_quota_result()}),
            )
            .await;
        };
        let (observation, ()) = tokio::join!(fetch_observation(cr, cw), peer);
        let observation = observation.unwrap();
        assert!(observation.account.is_none());
        assert_eq!(observation.windows.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn rejects_server_callbacks_duplicate_lengths_and_oversized_frames() {
        let missing_blank_headers = format!(
            "Content-Length: 2\r\n{}",
            "X-Header: a\r\n".repeat(MAX_HEADER_LINES)
        );
        for raw in [
            b"Content-Length: 45\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"p\":1}"
                .to_vec(),
            b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}".to_vec(),
            missing_blank_headers.into_bytes(),
            b"Content-Length: 9999999\r\n\r\n{}".to_vec(),
        ] {
            let (client, server) = tokio::io::duplex(4096);
            let (cr, cw) = tokio::io::split(client);
            let (sr, mut sw) = tokio::io::split(server);
            let peer = async {
                let mut reader = BufReader::new(sr);
                let _ = read_frame(&mut reader).await;
                let _ = sw.write_all(&raw).await;
                let _ = sw.flush().await;
            };
            let (windows, ()) = tokio::join!(fetch_windows(cr, cw), peer);
            assert_eq!(windows, None);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_disposes_owned_copilot_child() {
        use crate::runtime::codex_native::OwnedProcess;
        use std::process::{Command, Stdio};
        use std::time::Duration;

        let mut command = Command::new("/bin/sleep");
        command
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let owner = OwnedProcess::spawn(command).unwrap();
        let pid = owner.child_pid().unwrap();
        assert!(native_spawn::read_owned(owner, Duration::from_millis(30))
            .await
            .is_none());
        let gone = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let rc = unsafe { libc::kill(-pid, 0) };
                if rc != 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(gone.is_ok(), "timed-out copilot quota child must be gone");
    }
}
