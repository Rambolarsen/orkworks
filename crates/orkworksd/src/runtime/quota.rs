//! Shared quota window representation and Antigravity CLI usage reader.
//! Quota observations contain only validated numeric windows and timestamps,
//! never account identifiers or raw CLI responses.
use serde::Serialize;
use serde_json::Value;
use std::process::{Command, Stdio};
use std::time::Duration;

const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(18);
const MAX_BUCKET_LEN: usize = 80;

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuotaWindow {
    pub(crate) bucket: String,
    pub(crate) remaining_percent: f64,
    pub(crate) minutes: Option<u64>,
    pub(crate) resets_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unlimited: Option<bool>,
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

pub(crate) async fn read_antigravity_allowance() -> Option<Vec<QuotaWindow>> {
    let detected = crate::harness::detect::probe_installed_tool("agy")?.executable;
    let executable = std::path::absolute(&detected).ok()?;
    let directory = tempfile::tempdir().ok()?;
    let mut command = Command::new(&executable);
    command
        .args(["usage", "--json"])
        .current_dir(directory.path())
        .stdin(Stdio::null());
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
}
