//! ADR 0164. Observe only. No session handle or transition lock crosses an await.
use super::{readiness, Candidate, Signal};
use crate::runtime::{
    observed_status::AttentionWriteToken,
    prompt_authority::{registry, Completion, PromptAuthorityRegistry},
    session_runtime::{RuntimeIdentity, SessionRuntime},
};
use crate::AppState;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const BUDGET: Duration = Duration::from_secs(4);
struct Turn {
    identity: RuntimeIdentity,
    input: u64,
    attention: AttentionWriteToken,
}

impl Turn {
    fn capture(runtime: &SessionRuntime) -> Option<Self> {
        Some(Self {
            identity: runtime.identity(),
            input: runtime.input_generation,
            attention: runtime.attention_owner.snapshot()?,
        })
    }
    fn current(&self, runtime: &SessionRuntime) -> bool {
        runtime.matches_identity(&self.identity)
            && self.input == runtime.input_generation
            && runtime.attention_owner.owns(&self.attention)
    }

    // A stale read is discarded. Some(None) still reports Unknown.
    fn compare(
        &self,
        runtime: &SessionRuntime,
        event: &Completion,
        output: u64,
        started: Instant,
        signal: Option<Signal>,
    ) -> Option<Option<Candidate>> {
        if !event.current() || !self.current(runtime) || output != runtime.peon_output_revision {
            return None;
        }
        Some(readiness(
            signal.filter(|_| started.elapsed() < BUDGET),
            runtime.active_prompt_kind.is_some(),
            event.active || runtime.claude_background.active(Instant::now()),
            event.empty_parent,
        ))
    }
}

fn inspect<T>(
    state: &AppState,
    id: &str,
    read: impl FnOnce(&SessionRuntime) -> Option<T>,
) -> Option<T> {
    let sessions = state.sessions.lock().unwrap();
    let handle = sessions.get(id)?;
    if handle.info.lifecycle != "alive" || handle.info.lifecycle_phase != "active" {
        return None;
    }
    read(&handle.runtime)
}

struct Pending {
    state: std::sync::Weak<AppState>,
    turn: Turn,
    event: Completion,
    generation: String,
    native: String,
    ready_at: tokio::time::Instant,
}

// One worker per queued session. Replace its payload even at capacity.
fn enqueue<T>(queue: &mut Vec<(String, T)>, id: &str, value: T) -> bool {
    if let Some((_, slot)) = queue.iter_mut().find(|(key, _)| key == id) {
        *slot = value;
        return false;
    }
    if queue.len() >= 8 {
        return false;
    }
    queue.push((id.to_owned(), value));
    true
}

pub(crate) fn schedule(
    state: &Arc<AppState>,
    id: &str,
    generation: &str,
    native: &str,
    event: Completion,
) {
    static QUEUE: std::sync::Mutex<Vec<(String, Pending)>> = std::sync::Mutex::new(Vec::new());
    static SERIAL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let Some(turn) = inspect(state, id, Turn::capture) else {
        return;
    };
    let ready_at = tokio::time::Instant::now() + Duration::from_millis(750);
    let work = Pending {
        state: Arc::downgrade(state),
        turn,
        event,
        generation: generation.to_owned(),
        native: native.to_owned(),
        ready_at,
    };
    // A delayed writer acknowledgement must not replace a newer hook.
    let spawn = {
        let mut queue = QUEUE.lock().unwrap();
        work.event.current() && enqueue(&mut queue, id, work)
    };
    if !spawn {
        return;
    }
    let id = id.to_owned();
    tokio::spawn(async move {
        // A delay allows redraws. It never supplies evidence of readiness.
        tokio::time::sleep_until(ready_at).await;
        let slot = tokio::time::timeout(BUDGET, SERIAL.acquire()).await;
        let Pending {
            state,
            turn,
            event,
            generation,
            native,
            ready_at,
        } = {
            let mut pending = QUEUE.lock().unwrap();
            let Some(index) = pending.iter().position(|(key, _)| key == &id) else {
                return;
            };
            pending.swap_remove(index).1
        };
        let Ok(Ok(_slot)) = slot else { return };
        tokio::time::sleep_until(ready_at).await;
        if !event.current() {
            return;
        }
        let Some(state) = state.upgrade() else { return };
        let Some(before) = registry().sample_claude_root(&id, &generation) else {
            return;
        };
        let output = inspect(&state, &id, |runtime| {
            (event.current() && turn.current(runtime)).then_some(runtime.peon_output_revision)
        });
        let Some(output) = output else { return };
        if !registry().inventory_eligible(&id, &generation, &native, true, &before) {
            return;
        }
        let row = PromptAuthorityRegistry::inventory_sample(&native, &before, BUDGET).await;
        let Some(after) = registry().sample_claude_root(&id, &generation) else {
            return;
        };
        let _transition = state.prompt_transition_lock.lock().unwrap();
        if !after.continues(&before)
            || !registry().inventory_eligible(&id, &generation, &native, true, &after)
        {
            return;
        }
        let result = inspect(&state, &id, |runtime| {
            turn.compare(runtime, &event, output, before.at, row.map(|r| r.signal))
        });
        drop(_transition);
        if let Some(candidate) = result {
            use crate::metadata::attention_mutations::PromptStatus;
            let status = match candidate {
                Some(Candidate::Working) => PromptStatus::Work,
                Some(Candidate::Idle) => PromptStatus::Idle,
                // Only the authenticated notification route opens a request.
                Some(Candidate::NeedsYou) | None => PromptStatus::Unknown,
            };
            log_result(candidate);
            if inspect(&state, &id, |r| Some(r.claude_native)) != Some(true) {
                return;
            }
            tokio::task::spawn_blocking(move || {
                let id_for_check = id.clone();
                let app = crate::session_application::SessionApplication::new(state);
                app.publish_claude(&id, turn.identity.clone(), status, move |h| {
                    event.current()
                        && turn.current(&h.runtime)
                        && h.runtime.peon_output_revision == output
                        && registry().inventory_eligible(
                            &id_for_check,
                            &generation,
                            &native,
                            true,
                            &after,
                        )
                        && (status != PromptStatus::Idle
                            || !h.runtime.claude_background.active(Instant::now()))
                });
            });
        }
    });
}

fn log_result(result: Option<Candidate>) {
    #[cfg(debug_assertions)]
    {
        use crate::claude_diagnostics::{publish, Event};
        publish(match &result {
            Some(Candidate::NeedsYou) => Event::NeedsYou,
            Some(Candidate::Idle) => Event::Idle,
            Some(Candidate::Working) => Event::Working,
            None => Event::Unknown,
        });
    }
    let candidate = match result {
        Some(Candidate::NeedsYou) => "needs_you",
        Some(Candidate::Idle) => "idle",
        Some(Candidate::Working) => "working",
        None => "unknown",
    };
    tracing::debug!(target:crate::session_application::harness_reporting::CLAUDE_JOBS_TARGET,parent:None,candidate,"compared Claude foreground");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::prompt_authority::{ClaudeJobs, ClaudePrompt, TaskPresence};

    fn assert_stale_read_dropped(
        change: impl FnOnce(&mut SessionRuntime, &PromptAuthorityRegistry),
    ) {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
        registry.claude_submission("s", "gen", "native", (1, 0), ClaudePrompt::fixture(1));
        let stop = ClaudeJobs::Stop {
            tasks: TaskPresence::Empty,
        };
        let event = registry
            .observe_claude_jobs("s", "gen", "native", stop, ClaudePrompt::fixture(1), (1, 0))
            .unwrap()
            .completion
            .unwrap();
        let mut runtime = SessionRuntime::detached(24, 80);
        let turn = Turn::capture(&runtime).unwrap();
        let output = runtime.peon_output_revision;
        let idle = |runtime: &SessionRuntime, started| {
            turn.compare(runtime, &event, output, started, Some(Signal::Idle))
        };
        let now = Instant::now();
        assert_eq!(idle(&runtime, now), Some(Some(Candidate::Idle)));
        assert_eq!(idle(&runtime, now - BUDGET), Some(None));

        change(&mut runtime, &registry);
        assert_eq!(idle(&runtime, now), None);
    }

    #[test]
    fn claude_stop_without_prompt_identity_cannot_certify_idle() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
        let stop = ClaudeJobs::Stop {
            tasks: TaskPresence::Empty,
        };
        let event = registry
            .observe_claude_jobs("s", "gen", "native", stop, None, (1, 0))
            .unwrap()
            .completion
            .unwrap();
        assert!(!event.empty_parent);
    }

    #[test]
    fn claude_retired_snapshots_do_not_dispute_a_new_prompt() {
        use ClaudeJobs::*;
        use TaskPresence::*;
        for busy in [true, false] {
            let tasks = || if busy { Busy } else { Unknown };
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
            let a = ClaudePrompt::fixture(1);
            let b = ClaudePrompt::fixture(2);
            let report = |event, prompt, input| {
                registry
                    .observe_claude_jobs("s", "gen", "native", event, prompt, (input, 0))
                    .unwrap()
            };
            registry.claude_submission("s", "gen", "native", (1, 0), a);
            let agent = "a".repeat(64);
            assert!(
                report(
                    SubagentStart {
                        agent: agent.clone()
                    },
                    a,
                    1
                )
                .active
            );
            registry.claude_submission("s", "gen", "native", (2, 0), b);
            assert!(
                !report(
                    SubagentStop {
                        agent,
                        tasks: tasks()
                    },
                    a,
                    2
                )
                .active
            );
            let ready = || {
                report(Stop { tasks: Empty }, b, 2)
                    .completion
                    .unwrap()
                    .empty_parent
            };
            assert!(ready());
            assert!(!report(Stop { tasks: tasks() }, a, 2).active);
            assert!(ready());
            // A missing digest still carries possible current work.
            report(Stop { tasks: tasks() }, None, 2);
            assert!(!ready());
        }
    }

    #[test]
    fn claude_late_child_can_finish_without_clearing_another_prompts_work() {
        use ClaudeJobs::*;
        use TaskPresence::*;
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
        let a = ClaudePrompt::fixture(1);
        let b = ClaudePrompt::fixture(2);
        let report = |event, prompt, input| {
            registry
                .observe_claude_jobs("s", "gen", "native", event, prompt, (input, 0))
                .unwrap()
        };
        let empty = |prompt, input| {
            report(Stop { tasks: Empty }, prompt, input)
                .completion
                .unwrap()
        };
        registry.claude_submission("s", "gen", "native", (1, 0), a);
        let first = empty(a, 1);
        assert!(first.empty_parent);
        registry.claude_submission("s", "gen", "native", (2, 0), b);
        assert!(!first.current());
        assert!(!empty(a, 2).empty_parent);
        assert!(empty(b, 2).empty_parent);
        assert!(!empty(b, 3).empty_parent);
        let agent = "a".repeat(64);
        assert!(
            report(
                SubagentStart {
                    agent: agent.clone()
                },
                a,
                2
            )
            .active
        );
        assert!(empty(b, 2).active);
        assert!(report(Stop { tasks: Busy }, b, 2).active);
        assert!(
            report(
                SubagentStop {
                    agent,
                    tasks: Empty
                },
                a,
                2
            )
            .active
        );
        assert!(empty(a, 2).active);
        let disputed = empty(b, 2);
        assert!(!disputed.active && !disputed.empty_parent);
        registry.claude_submission("s", "gen", "native", (3, 0), a);
        assert!(!empty(a, 3).empty_parent);
    }

    #[test]
    fn claude_continuation_rechecks_foreground_without_reusing_an_empty_stop() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
        registry.claude_submission("s", "gen", "native", (1, 0), ClaudePrompt::fixture(1));
        let stop = |tasks, input: u8| {
            registry
                .observe_claude_jobs(
                    "s",
                    "gen",
                    "native",
                    ClaudeJobs::Stop { tasks },
                    ClaudePrompt::fixture(input),
                    (u64::from(input), 0),
                )
                .unwrap()
                .completion
                .unwrap()
        };
        let runtime = SessionRuntime::detached(24, 80);
        let turn = Turn::capture(&runtime).unwrap();
        let compare = |event: &Completion, signal| {
            turn.compare(
                &runtime,
                event,
                runtime.peon_output_revision,
                Instant::now(),
                Some(signal),
            )
        };
        let first = stop(TaskPresence::Empty, 1);
        let continued = stop(TaskPresence::Unknown, 1);
        assert_eq!(compare(&first, Signal::Idle), None);
        assert_eq!(compare(&continued, Signal::Idle), Some(None));
        assert_eq!(
            compare(&continued, Signal::Busy),
            Some(Some(Candidate::Working))
        );
        let disputed = stop(TaskPresence::Empty, 1);
        assert_eq!(compare(&disputed, Signal::Idle), Some(None));
        assert_eq!(
            compare(&disputed, Signal::Busy),
            Some(Some(Candidate::Working))
        );
        registry.claude_submission("s", "gen", "native", (2, 0), ClaudePrompt::fixture(2));
        assert!(!disputed.current());
        let next = stop(TaskPresence::Empty, 2);
        assert_eq!(compare(&next, Signal::Idle), Some(Some(Candidate::Idle)));
    }

    #[test]
    fn claude_unordered_parent_stops_do_not_restore_idle() {
        use TaskPresence::*;
        for evidence in [Busy, Unknown] {
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
            registry.claude_submission("s", "gen", "native", (1, 0), ClaudePrompt::fixture(1));
            let stop = |tasks| {
                registry
                    .observe_claude_jobs(
                        "s",
                        "gen",
                        "native",
                        ClaudeJobs::Stop { tasks },
                        ClaudePrompt::fixture(1),
                        (1, 0),
                    )
                    .unwrap()
                    .completion
                    .unwrap()
            };
            let first = stop(Empty);
            let pending = stop(evidence);
            assert!(!first.current());
            registry.claude_submission("s", "gen", "native", (1, 0), ClaudePrompt::fixture(1));
            registry.claude_submission("s", "other", "native", (2, 0), ClaudePrompt::fixture(2));
            registry.claude_submission("s", "gen", "other", (2, 0), ClaudePrompt::fixture(2));
            assert!(pending.current());
            for _ in 0..2 {
                let stale = stop(Empty);
                assert!(!pending.current());
                assert!(!stale.empty_parent);
                assert!(!stale.active);
            }
        }
    }

    #[test]
    fn claude_ambiguous_start_invalidates_ready_checks_until_reset() {
        use crate::runtime::claude_membership::MAX_JOBS;
        use ClaudeJobs::*;
        use TaskPresence::Empty;

        for count in [1, MAX_JOBS] {
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "gen", Some("old"));
            let bind =
                || registry.claude_submission("s", "gen", "old", (1, 0), ClaudePrompt::fixture(1));
            bind();
            let report = |event| {
                registry.observe_claude_jobs(
                    "s",
                    "gen",
                    "old",
                    event,
                    ClaudePrompt::fixture(1),
                    (1, 0),
                )
            };
            let parent = || report(Stop { tasks: Empty }).unwrap().completion.unwrap();
            for id in 0..count {
                report(SubagentStop {
                    agent: format!("{id:064x}"),
                    tasks: Empty,
                })
                .unwrap();
            }
            let runtime = SessionRuntime::detached(24, 80);
            let turn = Turn::capture(&runtime).unwrap();
            let compare = |event: &Completion, signal| {
                turn.compare(
                    &runtime,
                    event,
                    runtime.peon_output_revision,
                    Instant::now(),
                    Some(signal),
                )
            };
            let pending = parent();
            assert_eq!(compare(&pending, Signal::Idle), Some(Some(Candidate::Idle)));
            let id = if count == 1 { 0 } else { count };
            let start = || SubagentStart {
                agent: format!("{id:064x}"),
            };
            assert!(registry
                .observe_claude_jobs("s", "stale", "old", start(), None, (0, 0))
                .is_none());
            assert!(pending.current());
            assert!(report(start()).is_none());
            assert_eq!(compare(&pending, Signal::Idle), None);
            let later = parent();
            assert_eq!(compare(&later, Signal::Idle), Some(None));
            assert_eq!(
                compare(&later, Signal::Busy),
                Some(Some(Candidate::Working))
            );
            assert_eq!(
                compare(&later, Signal::Permission),
                Some(Some(Candidate::NeedsYou))
            );
            assert!(registry.reserve_reset("s", "claude-code", "/clear"));
            registry.cancel_reset("s");
            assert!(!parent().empty_parent);
            bind();
            assert_eq!(
                compare(&parent(), Signal::Idle),
                Some(Some(Candidate::Idle))
            );
        }
    }

    #[test]
    fn claude_completion_discards_idle_when_output_changes_during_read() {
        assert_stale_read_dropped(|runtime, _| runtime.peon_output_revision += 1);
    }

    #[test]
    fn claude_completion_discards_idle_when_input_resumes_during_read() {
        assert_stale_read_dropped(|runtime, _| runtime.input_generation += 1);
    }

    #[test]
    fn claude_completion_discards_idle_when_a_child_starts_during_read() {
        assert_stale_read_dropped(|_, registry| {
            let start = ClaudeJobs::SubagentStart {
                agent: "a".repeat(64),
            };
            registry
                .observe_claude_jobs("s", "gen", "native", start, None, (0, 0))
                .unwrap();
        });
    }

    #[test]
    fn claude_completion_cannot_cross_input_attention_or_runtime_replacement() {
        let mut runtime = SessionRuntime::detached(24, 80);
        let turn = Turn::capture(&runtime).unwrap();
        assert!(turn.current(&runtime));
        runtime.input_generation += 1;
        assert!(!turn.current(&runtime));
        let turn = Turn::capture(&runtime).unwrap();
        runtime.attention_owner.accepted_write().unwrap();
        assert!(!turn.current(&runtime));
        let turn = Turn::capture(&runtime).unwrap();
        assert!(!turn.current(&SessionRuntime::detached(24, 80)));
    }

    #[test]
    fn claude_burst_keeps_the_latest_stop_even_when_all_session_slots_are_taken() {
        let mut pending = Vec::new();
        for id in 0..8 {
            assert!(enqueue(&mut pending, &id.to_string(), 0));
        }
        for n in 1..=20 {
            assert!(!enqueue(&mut pending, "1", n));
        }
        assert!(!enqueue(&mut pending, "extra", 21));
        assert_eq!(pending.len(), 8);
        assert_eq!(pending[1].1, 20);
    }
    #[test]
    fn claude_automatic_continuation_needs_its_own_empty_stop() {
        use crate::runtime::prompt_authority::{ClaudeJobs::*, ClaudePrompt, TaskPresence::*};
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
        let agent = "b".repeat(64);
        let a = ClaudePrompt::fixture(1);
        let b = ClaudePrompt::fixture(2);
        let report = |event, prompt, receipt: u64| {
            registry
                .observe_claude_jobs("s", "gen", "native", event, prompt, (1, receipt))
                .unwrap()
        };
        registry.claude_submission("s", "gen", "native", (1, 1), a);
        assert!(
            report(
                SubagentStart {
                    agent: agent.clone()
                },
                a,
                1
            )
            .active
        );
        assert!(report(Stop { tasks: Busy }, a, 1).active);
        assert!(report(SubagentStop { agent, tasks: Busy }, a, 1).active);
        registry.claude_submission("s", "gen", "native", (1, 2), b);
        assert!(registry.claude_jobs_active("s"));
        let event = report(Stop { tasks: Empty }, b, 2).completion.unwrap();
        let mut runtime = SessionRuntime::detached(24, 80);
        runtime.committed_input_sequence = 1;
        runtime.input_generation = 1;
        let turn = Turn::capture(&runtime).unwrap();
        assert_eq!(
            turn.compare(
                &runtime,
                &event,
                runtime.peon_output_revision,
                Instant::now(),
                Some(Signal::Idle)
            )
            .unwrap(),
            Some(Candidate::Idle)
        );
    }
}
