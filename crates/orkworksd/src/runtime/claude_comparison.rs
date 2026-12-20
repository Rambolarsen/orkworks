//! Shadow comparisons on synthetic inputs only (ADR 0153).
//! A capture owns no session handle and cannot publish attention.

use super::claude_inventory::{decode, project, Candidate, Unavailable};
use super::observed_status::AttentionWriteToken;
use super::session_runtime::{RuntimeIdentity, SessionRuntime};
use std::time::Instant;

#[derive(Clone, Copy)]
struct Binding<'a> {
    runtime: &'a SessionRuntime,
    pid: u32,
    native_id: &'a str,
}

struct Capture {
    identity: RuntimeIdentity,
    pid: u32,
    native_id: String,
    input: u64,
    output: u64,
    attention: AttentionWriteToken,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Superseded,
    Unavailable(Unavailable),
    Compared {
        candidate: Candidate,
        agrees: Option<bool>,
    },
}

impl Capture {
    fn begin(binding: Binding<'_>) -> Self {
        let runtime = binding.runtime;
        Self {
            identity: runtime.identity(),
            pid: binding.pid,
            native_id: binding.native_id.into(),
            input: runtime.input_generation,
            output: runtime.peon_output_revision,
            attention: runtime
                .attention_owner
                .snapshot()
                .expect("synthetic attention token"),
        }
    }

    fn finish(
        self,
        current: Option<Binding<'_>>,
        inventory: &[u8],
        peon: Option<&crate::peon::PeonInference>,
        now: Instant,
    ) -> Outcome {
        let Some(binding) = current else {
            return Outcome::Superseded;
        };
        let runtime = binding.runtime;
        if runtime.identity() != self.identity
            || binding.pid != self.pid
            || binding.native_id != self.native_id
            || runtime.input_generation != self.input
            || runtime.peon_output_revision != self.output
            || !runtime.attention_owner.owns(&self.attention)
        {
            return Outcome::Superseded;
        }
        let signal = match decode(inventory, self.pid, &self.native_id) {
            Ok(signal) => signal,
            Err(reason) => return Outcome::Unavailable(reason),
        };
        let candidate = project(
            signal,
            runtime.active_prompt_kind.is_some(),
            runtime.claude_background.active(now),
        );
        let expected = match candidate {
            Candidate::Working => "working",
            Candidate::Idle => "idle",
            Candidate::NeedsYou => "needs_you",
        };
        let agrees =
            crate::metadata::canonical_attention(peon.and_then(|p| p.observed_status.as_deref()))
                .map(|status| status == expected);
        Outcome::Compared { candidate, agrees }
    }
}

fn bind(runtime: &SessionRuntime) -> Binding<'_> {
    Binding {
        runtime,
        pid: 42,
        native_id: "bca03a1b-a9b2-4441-b03e-14a78803b1d4",
    }
}

const READY: &[u8] = br#"[{"kind":"interactive","startedAt":1790000000000,"pid":42,"sessionId":"bca03a1b-a9b2-4441-b03e-14a78803b1d4","status":"idle"}]"#;

#[test]
fn same_snapshot_exposes_both_peon_disagreements_without_mutating_attention() {
    let mut runtime = SessionRuntime::detached(24, 80);
    let token = runtime.attention_owner.snapshot().unwrap();
    let now = Instant::now();
    let idle =
        crate::peon::parse_inference(r#"{"observedStatus":"idle","confidence":0.96}"#).unwrap();
    let busy =
        crate::peon::parse_inference(r#"{"observedStatus":"working","confidence":0.96}"#).unwrap();
    let compare = |r: &SessionRuntime, p: Option<&crate::peon::PeonInference>| {
        Capture::begin(bind(r)).finish(Some(bind(r)), READY, p, now)
    };
    runtime
        .claude_background
        .observe("⏵⏵ auto mode on · 1 shell · ↓ to manage", now);
    assert_eq!(
        compare(&runtime, Some(&idle)),
        Outcome::Compared {
            candidate: Candidate::Working,
            agrees: Some(false)
        }
    );
    runtime
        .claude_background
        .observe("⏺Background command \"Build\" completed(exitcode0)", now);
    assert_eq!(
        compare(&runtime, Some(&busy)),
        Outcome::Compared {
            candidate: Candidate::Idle,
            agrees: Some(false)
        }
    );
    assert_eq!(
        compare(&runtime, Some(&idle)),
        Outcome::Compared {
            candidate: Candidate::Idle,
            agrees: Some(true)
        }
    );
    assert_eq!(
        compare(&runtime, None),
        Outcome::Compared {
            candidate: Candidate::Idle,
            agrees: None
        }
    );
    assert!(runtime.attention_owner.owns(&token));
}

#[test]
fn a_late_snapshot_cannot_outlive_its_runtime_turn_binding_or_attention() {
    let mut runtime = SessionRuntime::detached(24, 80);
    let capture = || Capture::begin(bind(&runtime));
    let stale = |c: Capture, current: Option<Binding<'_>>| {
        assert_eq!(
            c.finish(current, READY, None, Instant::now()),
            Outcome::Superseded
        );
    };
    stale(capture(), None);
    stale(capture(), Some(bind(&SessionRuntime::detached(24, 80))));
    stale(
        capture(),
        Some(Binding {
            pid: 43,
            ..bind(&runtime)
        }),
    );
    stale(
        capture(),
        Some(Binding {
            native_id: "different",
            ..bind(&runtime)
        }),
    );
    let before = capture();
    runtime.input_generation += 1;
    stale(before, Some(bind(&runtime)));
    let before = Capture::begin(bind(&runtime));
    runtime.peon_output_revision += 1;
    stale(before, Some(bind(&runtime)));
    let before = Capture::begin(bind(&runtime));
    runtime.attention_owner.accepted_write().unwrap();
    stale(before, Some(bind(&runtime)));
}

#[test]
fn outstanding_hook_prompt_survives_ready_foreground_and_missing_inventory() {
    let mut runtime = SessionRuntime::detached(24, 80);
    for notification in ["permission_prompt", "elicitation_dialog"] {
        runtime.active_prompt_kind =
            Some(super::session_runtime::RuntimePromptKind::for_notification(
                "claude-code",
                runtime.active_prompt_kind,
                notification,
            ));
    }
    let binding = bind(&runtime);
    let run =
        |bytes: &[u8]| Capture::begin(binding).finish(Some(binding), bytes, None, Instant::now());
    assert_eq!(
        run(READY),
        Outcome::Compared {
            candidate: Candidate::NeedsYou,
            agrees: None
        }
    );
    assert_eq!(run(b"[]"), Outcome::Unavailable(Unavailable::Missing));
    assert!(runtime.active_prompt_kind.unwrap().is_elicitation());
}

#[test]
fn reset_reservation_invalidates_a_pending_inventory_even_before_new_input() {
    let registry = super::prompt_authority::PromptAuthorityRegistry::default();
    let runtime = SessionRuntime::detached(24, 80);
    let binding = bind(&runtime);
    registry.issue_with_native_id("local", "claude-code", "launch", Some(binding.native_id));
    let current = || {
        registry
            .native_id_matches("local", "claude-code", "launch", binding.native_id)
            .then_some(binding)
    };
    let capture = Capture::begin(current().unwrap());
    assert!(registry.reserve_reset("local", "claude-code", "/clear"));
    assert_eq!(
        capture.finish(current(), READY, None, Instant::now()),
        Outcome::Superseded
    );
}
