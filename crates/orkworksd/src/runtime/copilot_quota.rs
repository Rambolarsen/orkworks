//! Read-only GitHub Copilot CLI account quota reader over headless stdio JSON-RPC.
//! Quota observations contain only validated buckets, percentages, unlimited flags,
//! and reset timestamps — never account identifiers, tokens, or raw RPC responses.
use crate::runtime::quota::{parse_rfc3339_timestamp, QuotaWindow};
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
            let mut chars = spaced.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

fn unique_github_account_id(result: &Value) -> Option<String> {
    let accounts = result["accounts"].as_array()?;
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
                break;
            }
            let text = std::str::from_utf8(&line).ok()?;
            let (name, value) = text.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = Some(value.trim().parse::<u64>().ok()?);
            }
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
                return Some(RpcReply::Error(error["code"].as_i64()));
            }
            return reply.get("result").cloned().map(RpcReply::Ok);
        }
        None
    }
}

pub(crate) async fn fetch_windows(
    reader: impl AsyncRead + Unpin,
    writer: impl AsyncWrite + Unpin,
) -> Option<Vec<QuotaWindow>> {
    let mut client = Client {
        reader: BufReader::new(reader),
        writer,
        remaining_frames: MAX_FRAMES,
        remaining_bytes: MAX_RESPONSE_BYTES,
    };
    let quota_result = match client.call(1, "account.list", json!({})).await? {
        RpcReply::Ok(accounts_before) => {
            let account_id = unique_github_account_id(&accounts_before)?;
            let RpcReply::Ok(quota) = client
                .call(2, "account.getQuota", json!({ "accountId": account_id }))
                .await?
            else {
                return None;
            };
            let RpcReply::Ok(accounts_after) = client.call(3, "account.list", json!({})).await?
            else {
                return None;
            };
            if unique_github_account_id(&accounts_after).as_deref() != Some(account_id.as_str()) {
                return None;
            }
            quota
        }
        RpcReply::Error(Some(METHOD_NOT_FOUND)) => {
            let RpcReply::Ok(quota) = client.call(2, "account.getQuota", json!({})).await? else {
                return None;
            };
            quota
        }
        RpcReply::Error(_) => return None,
    };
    parse_copilot_quota_snapshots(&quota_result)
}

#[cfg(unix)]
mod unix_spawn {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;
    use tokio::process::{ChildStdin, ChildStdout};

    #[derive(PartialEq, Eq)]
    struct FileIdentity {
        dev: u64,
        ino: u64,
        size: u64,
        modified: std::time::SystemTime,
    }

    impl FileIdentity {
        fn read(path: &Path) -> Option<Self> {
            let metadata = std::fs::metadata(path).ok()?;
            if !metadata.is_file() {
                return None;
            }
            Some(Self {
                dev: metadata.dev(),
                ino: metadata.ino(),
                size: metadata.len(),
                modified: metadata.modified().ok()?,
            })
        }
    }

    pub(super) struct OwnedChild {
        pub(super) child: Option<Child>,
    }

    impl OwnedChild {
        pub(super) fn spawn(mut command: Command) -> Option<Self> {
            command.process_group(0);
            let child = command.spawn().ok()?;
            Some(Self { child: Some(child) })
        }

        pub(super) async fn shutdown(mut self) {
            let Some(mut child) = self.child.take() else {
                return;
            };
            let pid = child.id() as libc::pid_t;
            // SAFETY: pid is the process-group leader created with process_group(0)
            // and has not been reaped yet.
            unsafe {
                libc::kill(-pid, libc::SIGTERM);
            }
            let exited = tokio::time::timeout(Duration::from_millis(250), async {
                loop {
                    if let Ok(Some(_)) = child.try_wait() {
                        return true;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or(false);
            if !exited {
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
                let _ = child.wait();
            }
        }
    }

    impl Drop for OwnedChild {
        fn drop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let pid = child.id() as libc::pid_t;
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
                let _ = child.wait();
            }
        }
    }

    pub(super) async fn read_owned(
        mut owner: OwnedChild,
        timeout: Duration,
    ) -> Option<Vec<QuotaWindow>> {
        let child = owner.child.as_mut()?;
        let input = ChildStdin::from_std(child.stdin.take()?).ok()?;
        let output = ChildStdout::from_std(child.stdout.take()?).ok()?;
        let result = tokio::time::timeout(timeout, fetch_windows(output, input)).await;
        owner.shutdown().await;
        result.ok().flatten()
    }

    pub(super) async fn read_installed() -> Option<Vec<QuotaWindow>> {
        let detected = crate::harness::detect::probe_installed_tool("copilot")?.executable;
        let executable = std::path::absolute(&detected).ok()?;
        let identity = FileIdentity::read(&executable)?;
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
        let owner = OwnedChild::spawn(command)?;
        let windows = read_owned(owner, Duration::from_secs(18)).await?;
        if FileIdentity::read(&executable)? != identity {
            return None;
        }
        Some(windows)
    }
}

#[cfg(unix)]
pub(crate) async fn read_copilot_allowance() -> Option<Vec<QuotaWindow>> {
    unix_spawn::read_installed().await
}

#[cfg(not(unix))]
pub(crate) async fn read_copilot_allowance() -> Option<Vec<QuotaWindow>> {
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
                    "out_of_range": { "isUnlimitedEntitlement": false, "remainingPercentage": 101 }
                }
            })),
            None
        );
    }

    #[tokio::test]
    async fn binds_unique_github_account_before_and_after_quota_read() {
        let (client, server) = tokio::io::duplex(8192);
        let (cr, cw) = tokio::io::split(client);
        let (sr, mut sw) = tokio::io::split(server);
        let peer = async {
            let mut reader = BufReader::new(sr);
            let req1 = read_frame(&mut reader).await.unwrap();
            assert_eq!(req1["method"], "account.list");
            write_frame(
                &mut sw,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "accounts": [{
                            "accountId": "acct-1",
                            "kind": "gitHub",
                            "host": "https://github.com",
                            "login": "octocat"
                        }]
                    }
                }),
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
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "result": {
                        "accounts": [{
                            "accountId": "acct-1",
                            "kind": "gitHub",
                            "host": "https://github.com",
                            "login": "octocat"
                        }]
                    }
                }),
            )
            .await;
        };
        let (windows, ()) = tokio::join!(fetch_windows(cr, cw), peer);
        assert_eq!(windows.unwrap().len(), 3);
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
                    "result": { "accounts": [{ "accountId": "acct-2", "kind": "gitHub", "host": "https://github.com" }] }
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
        let (windows, ()) = tokio::join!(fetch_windows(cr, cw), peer);
        assert_eq!(windows.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn rejects_server_callbacks_and_oversized_content_length() {
        for raw in [
            b"Content-Length: 45\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"p\":1}"
                .to_vec(),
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
        use std::process::{Command, Stdio};
        use std::time::Duration;

        let mut command = Command::new("/bin/sleep");
        command
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let owner = unix_spawn::OwnedChild::spawn(command).unwrap();
        let pid = owner.child.as_ref().unwrap().id() as libc::pid_t;
        assert_eq!(
            unix_spawn::read_owned(owner, Duration::from_millis(30)).await,
            None
        );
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
