use super::quota::{account_scope, fetch_observation, quota_windows, QuotaWindow};
use crate::runtime::quota::{AccountKey, QuotaObservation};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn account(workspace: &str, origin: &str) -> Value {
    json!({
        "account": {"type": "chatgpt", "email": "private@example.test"},
        "workspaceRouting": {"chatgptAccountId": workspace, "backendOrigin": origin}
    })
}

fn sessions(workspace: &str) -> Value {
    json!({
        "activeSessionId": "login-a",
        "sessions": [
            {"sessionId": "login-b", "isActive": false, "selectedWorkspaceAccountId": workspace},
            {"sessionId": "login-a", "isActive": true, "selectedWorkspaceAccountId": workspace}
        ]
    })
}

fn limits() -> Value {
    json!({
        "accountId": "workspace-a",
        "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 90}},
        "rateLimitsByLimitId": {
            "codex": {
                "limitId": "codex",
                "primary": {"usedPercent": 25, "windowDurationMins": 300, "resetsAt": 1800000000},
                "secondary": {"usedPercent": 100, "windowDurationMins": 10080}
            },
            "other": {"limitId": "unrelated", "primary": {"usedPercent": 50}},
            "invalid": {"limitId": "invalid", "primary": {"usedPercent": -1}}
        }
    })
}

#[test]
fn account_scope_requires_the_active_chatgpt_billing_workspace() {
    let valid = account("workspace-a", "https://chatgpt.com");
    assert!(account_scope(&valid, &sessions("workspace-a")).is_some());
    assert!(account_scope(&valid, &sessions("workspace-b")).is_none());
    assert!(account_scope(
        &account("workspace-a", "https://chatgpt.com.example.test"),
        &sessions("workspace-a")
    )
    .is_none());
    assert!(account_scope(
        &json!({"account": {"type": "apiKey"}}),
        &sessions("workspace-a")
    )
    .is_none());
}

#[test]
fn quota_windows_prefers_verified_multi_bucket_shape_and_keeps_missing_reset() {
    assert_eq!(
        quota_windows(&limits()),
        vec![
            QuotaWindow {
                bucket: "codex".into(),
                remaining_percent: 75.0,
                minutes: Some(300),
                resets_at: Some(1800000000),
                unlimited: None,
            },
            QuotaWindow {
                bucket: "codex".into(),
                remaining_percent: 0.0,
                minutes: Some(10080),
                resets_at: None,
                unlimited: None,
            },
        ]
    );
    assert_eq!(
        quota_windows(&json!({
            "rateLimits": {"limitId": "legacy", "primary": {"usedPercent": 40}}
        }))[0]
            .remaining_percent,
        60.0
    );
}

async fn exchange(
    switch_account: bool,
    notify_change: bool,
    response: Value,
) -> Option<QuotaObservation> {
    let (client, server) = tokio::io::duplex(4096);
    let (client_read, client_write) = tokio::io::split(client);
    let (server_read, mut server_write) = tokio::io::split(server);
    let peer = async {
        let mut lines = BufReader::new(server_read).lines();
        let sequence = [
            ("initialize", json!({})),
            ("initialized", Value::Null),
            (
                "account/read",
                account("workspace-a", "https://chatgpt.com"),
            ),
            ("accountSession/list", sessions("workspace-a")),
            ("account/rateLimits/read", response),
            (
                "account/read",
                account(
                    if switch_account {
                        "workspace-b"
                    } else {
                        "workspace-a"
                    },
                    "https://chatgpt.com",
                ),
            ),
            (
                "accountSession/list",
                sessions(if switch_account {
                    "workspace-b"
                } else {
                    "workspace-a"
                }),
            ),
        ];
        for (index, (method, result)) in sequence.into_iter().enumerate() {
            let frame: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(frame["method"], method);
            let id = match index {
                1 => None,
                0 => Some(1),
                _ => Some(index as u64),
            };
            assert_eq!(frame["id"].as_u64(), id);
            if id.is_none() {
                assert!(frame.get("id").is_none());
            }
            match method {
                "account/read" => assert_eq!(frame["params"], json!({"refreshToken": false})),
                "accountSession/list" => {
                    assert_eq!(frame["params"], json!({"refreshWorkspaceMetadata": false}))
                }
                _ => {}
            }
            if let Some(id) = frame.get("id") {
                let reply = if method == "account/rateLimits/read" && result.get("error").is_some()
                {
                    json!({"id": id, "error": result["error"]})
                } else {
                    json!({"id": id, "result": result})
                };
                let reply = format!("{reply}\n");
                server_write.write_all(reply.as_bytes()).await.unwrap();
                if notify_change && method == "account/rateLimits/read" {
                    server_write
                        .write_all(b"{\"method\":\"account/updated\"}\n")
                        .await
                        .unwrap();
                }
            }
        }
    };
    let (result, ()) = tokio::join!(fetch_observation(client_read, client_write), peer);
    result
}

#[tokio::test]
async fn read_only_exchange_returns_windows_for_the_same_scope() {
    assert_eq!(
        exchange(false, false, limits())
            .await
            .unwrap()
            .windows
            .unwrap(),
        quota_windows(&limits())
    );
    assert!(exchange(true, false, limits()).await.is_none());
}

#[tokio::test]
async fn read_only_exchange_requires_the_response_billing_account() {
    let mut response = limits();
    for account_id in [json!("workspace-b"), json!(""), json!(42), Value::Null] {
        response["accountId"] = account_id;
        assert!(exchange(false, false, response.clone()).await.is_none());
    }
    response.as_object_mut().unwrap().remove("accountId");
    assert!(exchange(false, false, response).await.is_none());
}

#[tokio::test]
async fn quota_internal_error_requires_the_same_verified_account() {
    let error = json!({"error": {"code": -32603, "message": "synthetic quota error"}});
    let fresh = exchange(false, false, limits()).await.unwrap();
    let failed = exchange(false, false, error.clone()).await.unwrap();
    assert!(failed.windows.is_none());
    assert!(failed.account.is_some() && failed.account == fresh.account);
    assert!(failed.account != AccountKey::derive("codex", &["workspace-a", "login-b"]));
    assert!(exchange(true, false, error.clone()).await.is_none());
    assert!(exchange(false, true, error).await.is_none());
}

#[tokio::test]
async fn quota_exchange_rejects_server_callbacks_and_overlong_frames() {
    for reply in [
        b"{\"id\":123,\"method\":\"account/chatgptAuthTokens/refresh\"}\n".to_vec(),
        vec![b'x'; 512 * 1024 + 1],
    ] {
        let (client, server) = tokio::io::duplex(4096);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, mut server_write) = tokio::io::split(server);
        let peer = async {
            let mut lines = BufReader::new(server_read).lines();
            assert!(lines.next_line().await.unwrap().is_some());
            let _ = server_write.write_all(&reply).await;
            assert!(
                lines.next_line().await.unwrap().is_none(),
                "client must not answer a callback"
            );
        };
        let (result, ()) = tokio::join!(fetch_observation(client_read, client_write), peer);
        assert!(result.is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn quota_timeout_disposes_the_owned_child() {
    use super::{process_group_exists, quota::read_owned_allowance, OwnedProcess};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let mut command = Command::new("/bin/sleep");
    command
        .arg("30")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let owner = OwnedProcess::spawn(command).unwrap();
    let pid = owner.child.as_ref().unwrap().id() as libc::pid_t;
    assert!(read_owned_allowance(owner, Duration::from_millis(30))
        .await
        .is_none());
    tokio::time::timeout(Duration::from_secs(2), async {
        while process_group_exists(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("timed-out quota process group must be gone");
}
