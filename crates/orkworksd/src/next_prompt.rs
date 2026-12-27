//! A follow-up is disposable live state. Never merge it into session metadata.
use crate::privacy_authority::PeonAdmissionReceipt;
use crate::session_types::SessionInfo;
use crate::{AppState, SessionHandle};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub(crate) struct Candidate {
    prompt: String,
    reason: String,
    kind: String,
    confidence: f64,
}

impl std::fmt::Debug for Candidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Candidate(<redacted>)")
    }
}

fn safe_line(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 240
        && !text.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                )
        })
}

pub(crate) fn decode<'de, D>(d: D) -> Result<Option<Candidate>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(d)?;
    let supplied = !value.is_null();
    let candidate = serde_json::from_value::<Candidate>(value).ok().filter(|s| {
        (0.8..=1.0).contains(&s.confidence)
            && matches!(
                s.kind.as_str(),
                "continue" | "verify" | "review" | "debug" | "handover"
            )
            && safe_line(&s.prompt)
            && safe_line(&s.reason)
    });
    if supplied {
        tracing::debug!(
            accepted = candidate.is_some(),
            "Next Prompt candidate validation"
        );
    }
    Ok(candidate)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Suggestion {
    #[serde(flatten)]
    candidate: Candidate,
    turn: String,
    revision: String,
    output_cursor: u64,
    observed_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_done: Option<bool>,
}

pub(crate) struct Pending {
    suggestion: Suggestion,
    receipt: PeonAdmissionReceipt,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pending(<redacted>)")
    }
}

pub(crate) fn sensitive(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|line| crate::peon::password_prompt_line(line))
}

fn codex_terminal(info: &SessionInfo) -> bool {
    info.harness_id.as_deref().or(info.harness.as_deref()) == Some("codex")
        && info.attention_source() == Some("backend_inference")
        && info.attention_origin() == Some("codex_terminal")
        && info.observed_status.as_deref() == Some("idle")
}

fn completion(info: &SessionInfo) -> Option<&str> {
    let hook =
        info.attention_source() == Some("agent") && info.attention_origin() == Some("harness_hook");
    if info.lifecycle != "alive"
        || info.lifecycle_phase != "active"
        || info.attention.as_deref() != Some("idle")
        || !matches!(info.observed_status.as_deref(), Some("idle" | "done"))
        || !(hook || codex_terminal(info))
        || info.attention_reason.is_some()
        || info.needs_user_input == Some(true)
        || info.at_usage_limit == Some(true)
        || info.capacity_check_pending == Some(true)
    {
        return None;
    }
    info.provenance.attention_updated_at.as_deref()
}

// Separate from the terminal input generation, which also advances on focus
// reports. Peon output capture and persistence share this non-focus revision.
#[derive(Debug)]
pub(crate) struct PromptSlot<T> {
    pending: Option<T>,
    pub(crate) codex_done: Option<(u64, String)>,
    last_input: Option<chrono::DateTime<chrono::Utc>>,
    input_revision: u64,
    pub(crate) committed_terminal_sequence: Option<u64>,
    blocked_hook_stamp: Option<String>,
    expedited_turn: Option<String>,
}

impl<T> Default for PromptSlot<T> {
    fn default() -> Self {
        Self {
            pending: None,
            codex_done: None,
            last_input: None,
            input_revision: 0,
            committed_terminal_sequence: None,
            blocked_hook_stamp: None,
            expedited_turn: None,
        }
    }
}

impl<T> PromptSlot<T> {
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.is_none()
    }

    pub(crate) fn clear(&mut self) {
        self.pending = None;
    }

    pub(crate) fn input(&mut self, at: chrono::DateTime<chrono::Utc>) {
        self.clear();
        self.codex_done = None;
        self.last_input = Some(at);
        self.input_revision = self.input_revision.wrapping_add(1);
    }

    pub(crate) fn input_revision(&self) -> u64 {
        self.input_revision
    }

    pub(crate) fn block_hook_completion(&mut self, stamp: Option<String>) {
        self.clear();
        self.blocked_hook_stamp = stamp;
    }

    fn retain_current(&mut self, current: bool) {
        if !current {
            self.clear();
        }
    }
}

fn live_completion(handle: &SessionHandle) -> Option<&str> {
    // The terminal driver can close before a queued durable ending transition settles.
    if handle.runtime.commands_closed() {
        return None;
    }
    let stamp = completion(&handle.info)?;
    if handle.runtime.next_prompt.blocked_hook_stamp.as_deref() == Some(stamp) {
        return None;
    }
    if codex_terminal(&handle.info) {
        let (generation, done_at) = handle.runtime.next_prompt.codex_done.as_ref()?;
        if *generation != handle.runtime.run_generation() || done_at != stamp {
            return None;
        }
    }
    let completed = chrono::DateTime::parse_from_rfc3339(stamp).ok()?;
    if handle.runtime.active_prompt_kind.is_some()
        || handle
            .runtime
            .next_prompt
            .last_input
            .is_some_and(|input| completed <= input)
    {
        return None;
    }
    Some(stamp)
}

fn turn(handle: &SessionHandle, observed_at: &str) -> String {
    let runtime = &handle.runtime;
    format!(
        "{}:{}:{}",
        runtime.runtime_instance_id,
        runtime.run_generation(),
        observed_at
    )
}

/// Shorten the quiet wait for an existing output observation once per native
/// completion. Keep retries and subsequent redraws on the ordinary schedule.
pub(crate) fn expedite(handle: &mut SessionHandle) -> bool {
    let Some(stamp) = live_completion(handle) else {
        return false;
    };
    let key = turn(handle, stamp);
    if handle.runtime.next_prompt.expedited_turn.as_ref() == Some(&key) {
        return false;
    }
    handle.runtime.next_prompt.expedited_turn = Some(key);
    true
}

pub(crate) fn begin(handle: &mut SessionHandle) -> Option<(String, u64)> {
    handle.runtime.next_prompt.clear();
    // Capture the terminal boundary before inference. Later frames may
    // invalidate this turn before the next session snapshot is delivered.
    let stamp = live_completion(handle)?.to_owned();
    Some((stamp, handle.runtime.replay.next_cursor()))
}

pub(crate) fn finish(
    handle: &mut SessionHandle,
    completion: Option<(String, u64)>,
    revision: u64,
    candidate: Option<Candidate>,
    receipt: Option<PeonAdmissionReceipt>,
) {
    let Some(((observed_at, output_cursor), candidate)) = completion.zip(candidate) else {
        return;
    };
    let Some(receipt) = receipt else {
        return;
    };
    if live_completion(handle) != Some(observed_at.as_str())
        || handle.runtime.peon_output_revision != revision
    {
        return;
    }
    tracing::debug!("Next Prompt available for live projection");
    handle.runtime.next_prompt.pending = Some(Arc::new(Pending {
        suggestion: Suggestion {
            candidate,
            codex_done: codex_terminal(&handle.info).then_some(true),
            turn: turn(handle, &observed_at),
            output_cursor,
            observed_at,
            revision: revision.to_string(),
        },
        receipt,
    }));
}

fn current(handle: &SessionHandle, pending: &Pending) -> bool {
    let s = &pending.suggestion;
    s.turn == turn(handle, &s.observed_at)
        && s.revision == handle.runtime.peon_output_revision.to_string()
        && live_completion(handle) == Some(s.observed_at.as_str())
}

// Revalidate outside the sessions lock. A grant check can acquire workspace locks.
pub(crate) fn project(state: &AppState, infos: &mut [SessionInfo]) {
    // The renderer fits the terminal before the first inference can finish.
    // Provider diagnostics may be absent or change during that inference.
    for info in infos.iter_mut() {
        info.next_prompt_enabled = state.peon.config.enabled.then_some(true);
    }
    let Ok(mut sessions) = state.sessions.lock() else {
        return;
    };
    let candidates: Vec<_> = infos
        .iter()
        .enumerate()
        .filter_map(|(index, info)| {
            let handle = sessions.get_mut(&info.id)?;
            let pending = handle.runtime.next_prompt.pending.as_ref()?;
            let valid = state.peon.config.enabled && current(handle, pending);
            handle.runtime.next_prompt.retain_current(valid);
            let pending = handle.runtime.next_prompt.pending.as_ref()?;
            (completion(info) == Some(pending.suggestion.observed_at.as_str()))
                .then(|| (index, pending.clone()))
        })
        .collect();
    drop(sessions);
    for (index, pending) in candidates {
        let admitted = pending.receipt.revalidate_for_publication(state).is_ok();
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let info = &mut infos[index];
        let Some(handle) = sessions.get_mut(&info.id) else {
            continue;
        };
        let Some(latest) = handle.runtime.next_prompt.pending.as_ref() else {
            continue;
        };
        if Arc::ptr_eq(latest, &pending) {
            if admitted && current(handle, &pending) {
                info.prompt_suggestion = Some(pending.suggestion.clone());
            } else {
                handle.runtime.next_prompt.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_drops_pending_values_without_waiting_for_another_observation() {
        let value = Arc::new("private draft");
        let mut slot = PromptSlot::<Arc<&str>>::default();
        slot.pending = Some(value.clone());
        slot.input(chrono::Utc::now());
        assert_eq!(Arc::strong_count(&value), 1);
        slot.pending = Some(value.clone());
        slot.retain_current(false);
        assert_eq!(Arc::strong_count(&value), 1);
    }

    #[test]
    fn sensitivity_includes_earlier_rows_of_the_capture() {
        let mut lines = vec!["Password:".to_owned()];
        lines.extend(["a", "b", "c"].map(str::to_owned));
        assert!(sensitive(&lines));
        assert!(!sensitive(&lines[1..]));
    }

    #[test]
    fn requires_positive_native_completion() {
        let mut info = crate::test_support::test_session_info("s", "s", ".", "running", "now");
        info.attention = Some("idle".into());
        info.observed_status = Some("done".into());
        info.provenance.attention_source = Some("agent".into());
        info.provenance.attention_updated_at = Some("now".into());
        assert_eq!(completion(&info), None);
        info.provenance.attention_origin = Some("harness_hook".into());
        assert_eq!(completion(&info), Some("now"));
        info.observed_status = Some("stale".into());
        assert_eq!(completion(&info), None);
        info.observed_status = Some("idle".into());
        info.needs_user_input = Some(true);
        assert_eq!(completion(&info), None);
    }

    #[test]
    fn optional_suggestion_is_isolated_from_metadata() {
        let mut response = serde_json::json!({
            "confidence": 0.9, "summary": "Tests passed",
            "promptSuggestion": {
                "prompt": "Review the refresh guard.", "kind": "review",
                "reason": "The new test passed.", "confidence": 0.8
            }
        });
        let parse = |value: &serde_json::Value| crate::peon::parse_inference(&value.to_string());
        let good = parse(&response).unwrap();
        assert!(good.prompt_suggestion.is_some());
        let persisted = serde_json::to_string(&good).unwrap();
        assert!(!persisted.contains("refresh guard"));
        for invalid in [
            serde_json::json!({"confidence": 0.79}),
            serde_json::json!({"prompt": "first\nsecond"}),
            serde_json::json!({"prompt": "approve\u{1b}"}),
            serde_json::json!({"kind": "approve"}),
            serde_json::json!({"reason": 1}),
        ] {
            let mut bad = response.clone();
            for (key, value) in invalid.as_object().unwrap() {
                bad["promptSuggestion"][key] = value.clone();
            }
            let parsed = parse(&bad).unwrap();
            assert!(parsed.prompt_suggestion.is_none());
            assert_eq!(parsed.summary.as_deref(), Some("Tests passed"));
        }
        response["promptSuggestion"] = serde_json::Value::Null;
        assert!(parse(&response).unwrap().prompt_suggestion.is_none());
    }
}
