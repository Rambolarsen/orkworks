//! Shared quota window representation and Antigravity CLI usage reader.
//! Published observations contain only validated windows and timestamps;
//! verified probes may carry a private process-local comparison key.
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(windows)]
pub(crate) mod windows_process;
#[cfg(all(test, windows))]
mod windows_process_tests;

const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(18);
const MAX_BUCKET_LEN: usize = 80;

#[derive(Clone, Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuotaWindow {
    pub(crate) bucket: String,
    pub(crate) remaining_percent: f64,
    pub(crate) minutes: Option<u64>,
    pub(crate) resets_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unlimited: Option<bool>,
}

/// Local-only equality proof, never serialized, formatted, logged or persisted.
/// A process-random key prevents the digest from being a stable account identifier.
#[derive(PartialEq, Eq)]
pub(crate) struct AccountKey([u8; 32]);

impl AccountKey {
    pub(crate) fn derive(provider: &str, parts: &[&str]) -> Option<Self> {
        use sha2::{Digest, Sha256};
        use std::sync::OnceLock;

        static SECRET: OnceLock<Option<[u8; 32]>> = OnceLock::new();
        let secret = SECRET
            .get_or_init(|| {
                let mut bytes = [0; 32];
                getrandom::fill(&mut bytes).ok().map(|()| bytes)
            })
            .as_ref()?;
        // Hash the unambiguous, length-delimited tuple before keying the
        // fixed-size digest. The secret and output stay inside this process.
        let mut fields = Sha256::new();
        for part in std::iter::once(&provider).chain(parts.iter()) {
            fields.update((part.len() as u64).to_be_bytes());
            fields.update(part.as_bytes());
        }
        let mut keyed = Sha256::new();
        keyed.update(secret);
        keyed.update(fields.finalize());
        Some(Self(keyed.finalize().into()))
    }

    fn bind_executable(self, executable: &Path, identity: &str) -> Self {
        use sha2::{Digest, Sha256};

        let mut hash = Sha256::new();
        hash.update(self.0);
        for part in [
            executable.as_os_str().as_encoded_bytes(),
            identity.as_bytes(),
        ] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part);
        }
        Self(hash.finalize().into())
    }
}

/// A successful read, or an explicit quota failure with verified account scope.
/// None at the probe boundary means uncertainty and must invalidate retention.
pub(crate) struct QuotaObservation {
    pub(crate) account: Option<AccountKey>,
    pub(crate) windows: Option<Vec<QuotaWindow>>,
}

impl QuotaObservation {
    pub(crate) fn fresh(account: Option<AccountKey>, windows: Vec<QuotaWindow>) -> Self {
        Self {
            account,
            windows: Some(windows),
        }
    }

    pub(crate) fn bind_executable(mut self, executable: &Path, identity: &str) -> Self {
        self.account = self
            .account
            .map(|key| key.bind_executable(executable, identity));
        self
    }

    pub(crate) fn verified_failure(account: Option<AccountKey>) -> Option<Self> {
        Some(Self {
            account: Some(account?),
            windows: None,
        })
    }
}

fn parse_window_minutes(window: &str) -> Option<u64> {
    let trimmed = window.trim();
    match trimmed {
        "weekly" => return Some(7 * 24 * 60),
        "daily" => return Some(24 * 60),
        _ => {}
    }
    if let Some(hours) = trimmed.strip_suffix('h') {
        return hours
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .and_then(|value| value.checked_mul(60));
    }
    if let Some(minutes) = trimmed.strip_suffix('m') {
        return minutes.parse::<u64>().ok().filter(|value| *value > 0);
    }
    if let Some(days) = trimmed.strip_suffix('d') {
        return days
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .and_then(|value| value.checked_mul(24 * 60));
    }
    None
}

pub(crate) fn parse_rfc3339_timestamp(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp())
        .filter(|seconds| *seconds > 0)
}

fn parse_claude_reset_timestamp(value: &Value) -> Option<i64> {
    if let Some(seconds) = value.as_i64() {
        return (seconds > 0 && chrono::DateTime::from_timestamp(seconds, 0).is_some())
            .then_some(seconds);
    }
    if let Some(seconds) = value.as_f64() {
        if seconds.is_finite() && seconds > 0.0 && seconds <= i64::MAX as f64 {
            let truncated = seconds as i64;
            return chrono::DateTime::from_timestamp(truncated, 0)
                .is_some()
                .then_some(truncated);
        }
        return None;
    }
    value.as_str().and_then(parse_rfc3339_timestamp)
}

pub(crate) fn parse_claude_rate_limits(payload: &Value) -> Option<Vec<QuotaWindow>> {
    let mut windows = Vec::new();
    for (camel, snake, minutes) in [
        ("fiveHour", "five_hour", 5 * 60),
        ("sevenDay", "seven_day", 7 * 24 * 60),
    ] {
        let entry = payload.get(camel).or_else(|| payload.get(snake));
        let Some(entry) = entry.and_then(Value::as_object) else {
            continue;
        };
        let Some(used) = entry
            .get("usedPercentage")
            .or_else(|| entry.get("used_percentage"))
            .and_then(Value::as_f64)
        else {
            continue;
        };
        if !used.is_finite() || !(0.0..=100.0).contains(&used) {
            continue;
        }
        let resets_at = entry
            .get("resetsAt")
            .or_else(|| entry.get("resets_at"))
            .and_then(parse_claude_reset_timestamp);
        windows.push(QuotaWindow {
            bucket: "claude-code".into(),
            remaining_percent: 100.0 - used,
            minutes: Some(minutes),
            resets_at,
            unlimited: None,
        });
    }
    (!windows.is_empty()).then_some(windows)
}

fn valid_group_name(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_BUCKET_LEN
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed)
}

pub(crate) fn parse_antigravity_usage_json(bytes: &[u8]) -> Option<Vec<QuotaWindow>> {
    let payload: Value = serde_json::from_slice(bytes).ok()?;
    if payload["status"].as_str() != Some("SUCCESS")
        || payload["command"]["name"].as_str() != Some("usage")
    {
        return None;
    }
    let groups = payload["command"]["data"]["groups"].as_array()?;
    let mut windows = Vec::new();
    for group in groups {
        let Some(group_name) = group["name"].as_str().and_then(valid_group_name) else {
            continue;
        };
        let Some(buckets) = group["buckets"].as_array() else {
            continue;
        };
        for bucket in buckets {
            let Some(remaining_fraction) = bucket["remaining_fraction"].as_f64() else {
                continue;
            };
            if !remaining_fraction.is_finite() || !(0.0..=1.0).contains(&remaining_fraction) {
                continue;
            }
            let minutes = bucket["window"].as_str().and_then(parse_window_minutes);
            let resets_at = bucket["reset_time"]
                .as_str()
                .and_then(parse_rfc3339_timestamp);
            windows.push(QuotaWindow {
                bucket: group_name.to_string(),
                remaining_percent: remaining_fraction * 100.0,
                minutes,
                resets_at,
                unlimited: None,
            });
        }
    }
    (!windows.is_empty()).then_some(windows)
}

fn antigravity_usage_command(executable: &Path, directory: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .args(["usage", "--json"])
        .current_dir(directory)
        .stdin(Stdio::null());
    crate::probe_process::withhold_sidecar_environment(&mut command);
    command
}

pub(crate) async fn read_antigravity_allowance() -> Option<Vec<QuotaWindow>> {
    let detected = crate::harness::detect::probe_installed_tool("agy")?.executable;
    let executable = std::path::absolute(&detected).ok()?;
    let directory = tempfile::tempdir().ok()?;
    let mut command = antigravity_usage_command(&executable, directory.path());
    let output = crate::probe_process::run(
        &mut command,
        crate::probe_process::ProbePolicy {
            max_bytes: MAX_RESPONSE_BYTES,
            reject_overflow: true,
            require_success: true,
        },
        PROBE_TIMEOUT,
    )
    .await
    .ok()?;
    parse_antigravity_usage_json(&output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comparison_keys_are_scoped_to_provider_account_and_executable() {
        let key = || AccountKey::derive("codex", &["account-a", "login-a"]).unwrap();
        assert!(key() == key());
        assert!(Some(key()) != AccountKey::derive("copilot", &["account-a", "login-a"]));
        assert!(Some(key()) != AccountKey::derive("codex", &["account-a", "login-b"]));
        assert!(
            AccountKey::derive("codex", &["a", "bc"]) != AccountKey::derive("codex", &["ab", "c"])
        );
        let first = key().bind_executable(Path::new("codex"), "identity-a");
        assert!(first == key().bind_executable(Path::new("codex"), "identity-a"));
        assert!(first != key().bind_executable(Path::new("codex"), "identity-b"));
        assert!(first != key().bind_executable(Path::new("other-codex"), "identity-a"));
    }

    #[tokio::test]
    async fn antigravity_usage_does_not_receive_sidecar_tokens() {
        let _token = crate::test_support::open_plan_token::set("quota-secret").await;
        let command = antigravity_usage_command(Path::new("agy"), Path::new("."));
        assert!(command
            .get_envs()
            .any(|(key, value)| key == "ORKWORKS_OPEN_PLAN_TOKEN" && value.is_none()));
    }

    #[test]
    fn parses_antigravity_usage_groups_and_windows() {
        let payload = json!({
            "conversation_id": "",
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.99,
                                    "reset_time": "2026-12-22T07:13:31Z"
                                },
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.75,
                                    "reset_time": "2026-12-15T12:13:31Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 1
                                },
                                {
                                    "id": "3p-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0
                                }
                            ]
                        }
                    ]
                }
            }
        });
        let bytes = serde_json::to_vec(&payload).unwrap();
        let windows = parse_antigravity_usage_json(&bytes).unwrap();
        assert_eq!(
            windows,
            vec![
                QuotaWindow {
                    bucket: "Gemini Models".into(),
                    remaining_percent: 99.0,
                    minutes: Some(10080),
                    resets_at: Some(
                        chrono::DateTime::parse_from_rfc3339("2026-12-22T07:13:31Z")
                            .unwrap()
                            .timestamp()
                    ),
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Gemini Models".into(),
                    remaining_percent: 75.0,
                    minutes: Some(300),
                    resets_at: Some(
                        chrono::DateTime::parse_from_rfc3339("2026-12-15T12:13:31Z")
                            .unwrap()
                            .timestamp()
                    ),
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Claude and GPT models".into(),
                    remaining_percent: 100.0,
                    minutes: Some(10080),
                    resets_at: None,
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Claude and GPT models".into(),
                    remaining_percent: 0.0,
                    minutes: Some(300),
                    resets_at: None,
                    unlimited: None,
                },
            ]
        );
    }

    #[test]
    fn rejects_failed_wrong_command_or_invalid_buckets() {
        assert_eq!(parse_antigravity_usage_json(b"not json"), None);
        assert_eq!(
            parse_antigravity_usage_json(
                &serde_json::to_vec(&json!({
                    "status": "ERROR",
                    "command": { "name": "usage", "data": { "groups": [] } }
                }))
                .unwrap()
            ),
            None
        );
        assert_eq!(
            parse_antigravity_usage_json(
                &serde_json::to_vec(&json!({
                    "status": "SUCCESS",
                    "command": {
                        "name": "models",
                        "data": {
                            "groups": [{
                                "name": "Gemini",
                                "buckets": [{ "window": "5h", "remaining_fraction": 0.5 }]
                            }]
                        }
                    }
                }))
                .unwrap()
            ),
            None
        );
        assert_eq!(
            parse_antigravity_usage_json(
                &serde_json::to_vec(&json!({
                    "status": "SUCCESS",
                    "command": {
                        "name": "usage",
                        "data": {
                            "groups": [
                                {
                                    "name": "Bad\nName",
                                    "buckets": [{ "window": "5h", "remaining_fraction": 0.5 }]
                                },
                                {
                                    "name": "OutOfRange",
                                    "buckets": [
                                        { "window": "5h", "remaining_fraction": -0.1 },
                                        { "window": "5h", "remaining_fraction": 1.1 }
                                    ]
                                }
                            ]
                        }
                    }
                }))
                .unwrap()
            ),
            None
        );
    }

    #[test]
    fn parses_additional_window_units_and_ignores_invalid_reset_time() {
        let payload = json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [{
                        "name": "Extra",
                        "buckets": [
                            { "window": "daily", "remaining_fraction": 0.5, "reset_time": "not-a-timestamp" },
                            { "window": "30m", "remaining_fraction": 0.25 },
                            { "window": "2d", "remaining_fraction": 0.75 },
                            { "window": "custom", "remaining_fraction": 1.0 }
                        ]
                    }]
                }
            }
        });
        let windows = parse_antigravity_usage_json(&serde_json::to_vec(&payload).unwrap()).unwrap();
        assert_eq!(
            windows,
            vec![
                QuotaWindow {
                    bucket: "Extra".into(),
                    remaining_percent: 50.0,
                    minutes: Some(1440),
                    resets_at: None,
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Extra".into(),
                    remaining_percent: 25.0,
                    minutes: Some(30),
                    resets_at: None,
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Extra".into(),
                    remaining_percent: 75.0,
                    minutes: Some(2880),
                    resets_at: None,
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "Extra".into(),
                    remaining_percent: 100.0,
                    minutes: None,
                    resets_at: None,
                    unlimited: None,
                },
            ]
        );
    }

    #[test]
    fn parses_claude_rate_limits_windows_and_rejects_invalid_values() {
        let camel = json!({
            "fiveHour": { "usedPercentage": 12.5, "resetsAt": 1800000000 },
            "sevenDay": { "usedPercentage": 25.0, "resetsAt": "2026-12-22T07:13:31Z" }
        });
        let windows = parse_claude_rate_limits(&camel).unwrap();
        assert_eq!(
            windows,
            vec![
                QuotaWindow {
                    bucket: "claude-code".into(),
                    remaining_percent: 87.5,
                    minutes: Some(300),
                    resets_at: Some(1_800_000_000),
                    unlimited: None,
                },
                QuotaWindow {
                    bucket: "claude-code".into(),
                    remaining_percent: 75.0,
                    minutes: Some(10080),
                    resets_at: Some(
                        chrono::DateTime::parse_from_rfc3339("2026-12-22T07:13:31Z")
                            .unwrap()
                            .timestamp()
                    ),
                    unlimited: None,
                },
            ]
        );
        let snake = json!({
            "five_hour": { "used_percentage": 100, "resets_at": -5 }
        });
        assert_eq!(
            parse_claude_rate_limits(&snake),
            Some(vec![QuotaWindow {
                bucket: "claude-code".into(),
                remaining_percent: 0.0,
                minutes: Some(300),
                resets_at: None,
                unlimited: None,
            }])
        );
        assert_eq!(
            parse_claude_rate_limits(&json!({
                "fiveHour": { "usedPercentage": 101.0 }
            })),
            None
        );
        assert_eq!(parse_claude_rate_limits(&json!({})), None);
    }
}
