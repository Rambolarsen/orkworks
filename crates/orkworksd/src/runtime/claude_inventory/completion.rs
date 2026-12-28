//! ADR 0164. Observe only. No session handle or transition lock crosses an await.
use super::{readiness, Candidate};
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
    if !enqueue(&mut QUEUE.lock().unwrap(), id, work) {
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
            if !event.current() || !turn.current(runtime) || output != runtime.peon_output_revision
            {
                return None;
            }
            let signal = row
                .filter(|_| before.at.elapsed() < BUDGET)
                .map(|r| r.signal);
            let candidate = readiness(
                signal,
                runtime.active_prompt_kind.is_some(),
                event.active || runtime.claude_background.active(Instant::now()),
                event.empty_parent,
            );
            Some(candidate)
        });
        drop(_transition);
        if let Some(candidate) = result {
            log_result(candidate);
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
}
