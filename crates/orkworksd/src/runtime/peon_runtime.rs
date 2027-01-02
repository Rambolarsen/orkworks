use crate::peon_evaluation_capture::{Claim, Error as CaptureError, Scope, Unavailable};
use crate::runtime::session_runtime::{RuntimeGeneration, RuntimeIdentity};
use crate::workspace_runtime::iso_now;
use crate::{peon, providers, AppState};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

// A busy terminal must not postpone observing pending evidence indefinitely.
const MAX_OUTPUT_OBSERVATION_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

struct PendingOutputObservation {
    runtime_identity: RuntimeIdentity,
    input_generation: u64,
    min_revision: u64,
    since: tokio::time::Instant,
}

const MAX_DIAGNOSTIC_TEXT_CHARS: usize = 240;
const PEON_SHUTDOWN_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);
const PEON_PRIVACY_BLOCKED_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn bounded_diagnostic_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_DIAGNOSTIC_TEXT_CHARS)
        .collect()
}

fn bounded_error_summary(error: &str) -> String {
    let summary = bounded_diagnostic_text(error);
    if summary.trim().is_empty() {
        "provider inference failed".to_string()
    } else {
        summary
    }
}

fn provider_error_summary(result: &providers::ProviderRunResult) -> String {
    result
        .attempts
        .iter()
        .rev()
        .find_map(|attempt| {
            result
                .runtime
                .get(&attempt.provider_id)
                .and_then(|runtime| runtime.last_error_summary.as_deref())
        })
        .map(bounded_error_summary)
        .unwrap_or_else(|| "all configured providers failed".to_string())
}

#[derive(Default)]
struct ProviderFailureContext {
    provider_id: Option<String>,
    provider_model: Option<String>,
}

fn provider_failure_context(result: &providers::ProviderRunResult) -> ProviderFailureContext {
    result
        .attempts
        .iter()
        .rev()
        .find(|attempt| matches!(attempt.outcome, providers::AttemptOutcome::Failed))
        .map(|attempt| ProviderFailureContext {
            provider_id: Some(attempt.provider_id.clone()),
            provider_model: result
                .runtime
                .get(&attempt.provider_id)
                .and_then(|runtime| runtime.provider_model.clone()),
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PeonDiagnosticAttempt {
    pub(crate) generation: u64,
    pub(crate) runtime_identity: RuntimeIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PeonOutputCaptureIdentity {
    pub(crate) input_generation: u64,
    pub(crate) min_revision: u64,
    pub(crate) first_revision: u64,
    pub(crate) last_revision: u64,
    pub(crate) runtime_instance_id: String,
    pub(crate) run_generation: u64,
}

impl PeonOutputCaptureIdentity {
    // Terminal focus reports advance the native input fence, but do not
    // answer a prompt or supersede the output Peon is already observing.
    pub(crate) fn is_current_for(
        &self,
        runtime: &crate::runtime::session_runtime::SessionRuntime,
    ) -> bool {
        self.is_current(
            runtime.next_prompt.input_revision(),
            runtime.min_peon_output_revision,
            &runtime.identity(),
        )
    }

    fn is_current(
        &self,
        input_generation: u64,
        min_revision: u64,
        runtime_identity: &RuntimeIdentity,
    ) -> bool {
        output_inference_is_current(
            self.input_generation,
            self.min_revision,
            input_generation,
            min_revision,
        ) && self.runtime_instance_id == runtime_identity.runtime_instance_id
            && self.run_generation == runtime_identity.run_generation
    }
}

pub(crate) struct AttemptContext {
    view: AttemptContextView,
}

#[derive(Clone)]
pub(crate) struct AttemptContextView {
    state: Arc<AppState>,
    session_id: String,
    attempt: PeonDiagnosticAttempt,
    cancellation: Arc<AtomicBool>,
}

impl AttemptContext {
    pub(crate) fn new(
        state: Arc<AppState>,
        session_id: String,
        attempt: PeonDiagnosticAttempt,
        cancellation: Arc<AtomicBool>,
    ) -> Self {
        Self {
            view: AttemptContextView {
                state,
                session_id,
                attempt,
                cancellation,
            },
        }
    }

    fn view(&self) -> AttemptContextView {
        self.view.clone()
    }

    fn session_id(&self) -> &str {
        self.view.session_id()
    }

    fn state(&self) -> &Arc<AppState> {
        self.view.state()
    }

    fn attempt(&self) -> &PeonDiagnosticAttempt {
        self.view.attempt()
    }

    fn is_current(&self) -> bool {
        self.view.is_current()
    }

    fn cancellation_flag(&self) -> Arc<AtomicBool> {
        self.view.cancellation_flag()
    }

    fn complete(&self, result: &providers::ProviderRunResult) -> bool {
        self.view.complete(result)
    }

    fn fail(
        &self,
        reason: &str,
        error: &str,
        provider_failure: Option<&ProviderFailureContext>,
    ) -> bool {
        self.view.fail(reason, error, provider_failure)
    }

    fn block_privacy(
        &self,
        reason: crate::privacy_authority::PeonPrivacyBlockReason,
        provider_failure: Option<&ProviderFailureContext>,
    ) -> bool {
        self.view.block_privacy(reason, provider_failure)
    }

    fn timeout(&self, provider_failure: Option<&ProviderFailureContext>) {
        self.view.timeout(provider_failure);
    }
}

impl Drop for AttemptContext {
    fn drop(&mut self) {
        self.view
            .state
            .peon
            .cleanup_attempt(self.session_id(), self.attempt());
        self.view.state.updates.status_changed();
    }
}

impl AttemptContextView {
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    pub(crate) fn state(&self) -> &Arc<AppState> {
        &self.state
    }

    pub(crate) fn attempt(&self) -> &PeonDiagnosticAttempt {
        &self.attempt
    }

    pub(crate) fn cancellation_flag(&self) -> Arc<AtomicBool> {
        self.cancellation.clone()
    }

    pub(crate) fn is_current(&self) -> bool {
        if self.cancellation.load(Ordering::SeqCst) {
            return false;
        }
        let sessions = self.state.sessions.lock().unwrap();
        sessions
            .get(&self.session_id)
            .is_some_and(|handle| self.is_current_with_session(handle))
    }

    pub(crate) fn is_current_with_session(&self, handle: &crate::SessionHandle) -> bool {
        !self.cancellation.load(Ordering::SeqCst)
            && handle
                .runtime
                .matches_identity(&self.attempt.runtime_identity)
            && handle.info.lifecycle_phase == "active"
            && self
                .state
                .peon
                .diagnostic_attempt_is_current(&self.session_id, &self.attempt)
    }

    /// Runs only bounded in-memory work while this attempt remains owned.
    /// Do not re-enter Peon state or perform I/O/waits in the callback. Try-locks
    /// avoid waiting for diagnostic/in-flight owners while sessions are held.
    pub(crate) fn with_current_session<T>(
        &self,
        handle: &mut crate::SessionHandle,
        apply: impl FnOnce(&mut crate::SessionHandle) -> T,
    ) -> Option<T> {
        let leases = diagnostic_leases().try_lock().ok()?;
        let diagnostics = self.state.peon.diagnostics.try_read().ok()?;
        if !handle
            .runtime
            .matches_identity(&self.attempt.runtime_identity)
            || handle.info.lifecycle_phase != "active"
            || leases.get(&self.session_id)
                != Some(&(
                    self.attempt.generation,
                    self.attempt.runtime_identity.clone(),
                ))
            || !diagnostics.get(&self.session_id).is_some_and(|entry| {
                entry.attempt_generation == self.attempt.generation
                    && matches!(
                        entry.snapshot.scheduler_state,
                        crate::session_types::PeonSchedulerState::InFlight
                            | crate::session_types::PeonSchedulerState::Completed
                            | crate::session_types::PeonSchedulerState::Failed
                            | crate::session_types::PeonSchedulerState::Blocked
                    )
            })
        {
            return None;
        }
        // This atomic load is callback admission relative to shutdown's
        // immediate store. Already admitted bounded callbacks may finish;
        // each later callback (including publication) must validate again.
        if self.cancellation.load(Ordering::SeqCst) {
            return None;
        }
        let result = apply(handle);
        drop(diagnostics);
        drop(leases);
        Some(result)
    }

    // This callback can run under the provider/grant admission locks. Never
    // wait on workspace/session/diagnostic owners or perform I/O here.
    fn with_current_capture_scope<T>(
        &self,
        scope: &Scope,
        range: &PeonOutputCaptureIdentity,
        apply: impl FnOnce() -> T,
    ) -> Option<T> {
        if scope.session_id != self.session_id || scope.runtime != self.attempt.runtime_identity {
            return None;
        }
        let workspace = self.state.workspace.try_lock().ok()?;
        if workspace.as_ref()?.workflow_observations.instance_id() != scope.workspace_instance {
            return None;
        }
        let mut sessions = self.state.sessions.try_lock().ok()?;
        let handle = sessions.get_mut(&self.session_id)?;
        if handle.info.created_at != scope.session_created_at
            || !range.is_current_for(&handle.runtime)
        {
            return None;
        }
        self.with_current_session(handle, |_| apply())
    }

    fn complete(&self, result: &providers::ProviderRunResult) -> bool {
        self.is_current()
            && self
                .state
                .peon
                .complete_attempt(&self.session_id, &self.attempt, result)
    }

    fn fail(
        &self,
        reason: &str,
        error: &str,
        provider_failure: Option<&ProviderFailureContext>,
    ) -> bool {
        self.is_current()
            && self.state.peon.fail_attempt(
                &self.session_id,
                &self.attempt,
                reason,
                error,
                provider_failure.and_then(|failure| failure.provider_id.as_deref()),
                provider_failure.and_then(|failure| failure.provider_model.as_deref()),
            )
    }

    fn block_privacy(
        &self,
        reason: crate::privacy_authority::PeonPrivacyBlockReason,
        provider_failure: Option<&ProviderFailureContext>,
    ) -> bool {
        self.is_current()
            && self.state.peon.block_attempt_privacy(
                &self.session_id,
                &self.attempt,
                reason,
                provider_failure.and_then(|failure| failure.provider_id.as_deref()),
                provider_failure.and_then(|failure| failure.provider_model.as_deref()),
            )
    }

    fn discard_for_privacy(
        &self,
        previous_last_success: Option<String>,
        provider_failure: Option<&ProviderFailureContext>,
    ) -> bool {
        self.is_current()
            && self.state.peon.discard_attempt_privacy_after_send(
                &self.session_id,
                &self.attempt,
                previous_last_success,
                provider_failure.and_then(|failure| failure.provider_id.as_deref()),
                provider_failure.and_then(|failure| failure.provider_model.as_deref()),
            )
    }

    fn timeout(&self, provider_failure: Option<&ProviderFailureContext>) {
        if self.is_current() {
            self.state.peon.timeout_attempt_with_context(
                &self.session_id,
                &self.attempt,
                provider_failure,
            );
        }
    }

    pub(crate) fn refresh_observation_count(&self, count: Option<usize>) {
        if self.is_current() {
            self.state
                .peon
                .refresh_observation_count(&self.session_id, &self.attempt, count);
        }
    }
}

type DiagnosticLease = (u64, RuntimeIdentity);

static DIAGNOSTIC_LEASES: OnceLock<Mutex<HashMap<String, DiagnosticLease>>> = OnceLock::new();

/// Arm/read/consume under the runtime generation and attempt-start fence.
/// Called under existing provider/grant admission: only nonblocking application
/// locks and bounded in-memory callbacks are permitted here.
pub(crate) fn with_capture_live_session<T>(
    state: &AppState,
    session_id: &str,
    workspace_instance: u64,
    operation: impl FnOnce(&str, RuntimeIdentity, u64) -> T,
) -> Result<T, CaptureError> {
    if !state.peon.config.enabled {
        return Err(CaptureError::NotCurrent);
    }
    let workspace = state.workspace.try_lock().map_err(capture_lock_error)?;
    if workspace
        .as_ref()
        .ok_or(CaptureError::NotCurrent)?
        .workflow_observations
        .instance_id()
        != workspace_instance
    {
        return Err(CaptureError::NotCurrent);
    }
    let sessions = state.sessions.try_lock().map_err(capture_lock_error)?;
    let handle = sessions.get(session_id).ok_or(CaptureError::NotCurrent)?;
    if handle.info.lifecycle_phase != "active"
        || handle.runtime.commands_closed()
        || *handle.kill_tx.borrow()
        || handle.resume_in_progress
    {
        return Err(CaptureError::NotCurrent);
    }
    let _leases = diagnostic_leases().try_lock().map_err(capture_lock_error)?;
    let diagnostics = state
        .peon
        .diagnostics
        .try_read()
        .map_err(capture_lock_error)?;
    let after_attempt = diagnostics
        .get(session_id)
        .map_or(0, |entry| entry.attempt_generation);
    Ok(operation(
        &handle.info.created_at,
        handle.runtime.identity(),
        after_attempt,
    ))
}

fn capture_lock_error<T>(error: std::sync::TryLockError<T>) -> CaptureError {
    match error {
        std::sync::TryLockError::WouldBlock => CaptureError::Busy,
        std::sync::TryLockError::Poisoned(_) => CaptureError::Poisoned,
    }
}

fn diagnostic_leases() -> &'static Mutex<HashMap<String, DiagnosticLease>> {
    DIAGNOSTIC_LEASES.get_or_init(|| Mutex::new(HashMap::new()))
}

impl crate::PeonState {
    fn diagnostic_entry<'a>(
        &self,
        diagnostics: &'a mut std::collections::HashMap<String, crate::PeonDiagnosticEntry>,
        leases: &HashMap<String, DiagnosticLease>,
        session_id: &str,
    ) -> Option<&'a mut crate::PeonDiagnosticEntry> {
        if !diagnostics.contains_key(session_id) {
            if diagnostics.len() >= crate::MAX_PEON_DIAGNOSTIC_SESSIONS {
                let evictable_id = diagnostics
                    .keys()
                    .find(|id| !leases.contains_key(*id))
                    .cloned();
                let Some(evictable_id) = evictable_id else {
                    return None;
                };
                diagnostics.remove(&evictable_id);
            }
            diagnostics.insert(session_id.to_string(), crate::PeonDiagnosticEntry::new());
        }
        diagnostics.get_mut(session_id)
    }

    fn mark_candidate(&self, session_id: &str) {
        let leases = diagnostic_leases().lock().unwrap();
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = self.diagnostic_entry(&mut diagnostics, &leases, session_id) else {
            return;
        };
        if matches!(
            entry.snapshot.scheduler_state,
            crate::session_types::PeonSchedulerState::Failed
                | crate::session_types::PeonSchedulerState::Blocked
        ) {
            entry.snapshot.clear_failure_context();
        }
        entry.privacy_blocked_retry_after = None;
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Candidate;
        entry.snapshot.reason = Some("selected_for_inference".to_string());
    }

    fn begin_attempt(
        &self,
        session_id: &str,
        runtime_identity: RuntimeIdentity,
    ) -> Option<PeonDiagnosticAttempt> {
        let mut leases = diagnostic_leases().lock().unwrap();
        let mut diagnostics = self.diagnostics.write().unwrap();
        let entry = self.diagnostic_entry(&mut diagnostics, &leases, session_id)?;
        if entry.snapshot.scheduler_state == crate::session_types::PeonSchedulerState::InFlight {
            return None;
        }
        entry.attempt_generation = entry.attempt_generation.saturating_add(1);
        entry.runtime_identity = Some(runtime_identity.clone());
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::InFlight;
        entry.snapshot.reason = None;
        // The health monitor measures provider time, excluding the slot wait.
        entry.snapshot.last_attempt_at = None;
        entry.snapshot.attempt_count = Some(
            entry
                .snapshot
                .attempt_count
                .unwrap_or_default()
                .saturating_add(1),
        );
        entry.snapshot.provider_id = None;
        entry.snapshot.provider_model = None;
        entry.snapshot.error_summary = None;
        let attempt = PeonDiagnosticAttempt {
            generation: entry.attempt_generation,
            runtime_identity,
        };
        leases.insert(
            session_id.to_string(),
            (attempt.generation, attempt.runtime_identity.clone()),
        );
        Some(attempt)
    }

    fn mark_dispatched(&self, id: &str, attempt: &PeonDiagnosticAttempt) -> bool {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(id) else {
            return false;
        };
        if entry.attempt_generation != attempt.generation
            || entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight
        {
            return false;
        }
        entry.snapshot.last_attempt_at = Some(iso_now());
        true
    }

    pub(crate) fn diagnostic_attempt_is_current(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
    ) -> bool {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let diagnostics = self.diagnostics.read().unwrap();
        diagnostics.get(session_id).is_some_and(|entry| {
            entry.attempt_generation == attempt.generation
                && matches!(
                    entry.snapshot.scheduler_state,
                    crate::session_types::PeonSchedulerState::InFlight
                        | crate::session_types::PeonSchedulerState::Completed
                        | crate::session_types::PeonSchedulerState::Failed
                        | crate::session_types::PeonSchedulerState::Blocked
                )
        })
    }

    pub(crate) fn invalidate_diagnostic_attempt(
        &self,
        session_id: &str,
        expected_runtime_identity: Option<&RuntimeIdentity>,
    ) -> bool {
        let mut leases = diagnostic_leases().lock().unwrap();
        let owns_diagnostics = match expected_runtime_identity {
            None => true,
            Some(expected_runtime_identity) => match leases.get(session_id) {
                Some((_, identity)) => identity == expected_runtime_identity,
                None => self
                    .diagnostics
                    .read()
                    .unwrap()
                    .get(session_id)
                    .and_then(|entry| entry.runtime_identity.as_ref())
                    .is_none_or(|identity| identity == expected_runtime_identity),
            },
        };
        if !owns_diagnostics {
            return false;
        }
        leases.remove(session_id);
        self.diagnostics.write().unwrap().remove(session_id);
        self.in_flight.write().unwrap().remove(session_id);
        let _ = self
            .evaluation_capture
            .revoke_session(session_id, expected_runtime_identity);
        true
    }

    fn complete_attempt(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        result: &providers::ProviderRunResult,
    ) -> bool {
        if result.inference.is_none() {
            return false;
        }
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return false;
        };
        if entry.attempt_generation != attempt.generation
            || entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight
        {
            return false;
        }

        let successful_attempt = result
            .attempts
            .iter()
            .rev()
            .find(|attempt| attempt.outcome == providers::AttemptOutcome::Succeeded);
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Completed;
        entry.snapshot.reason = Some("inference_succeeded".to_string());
        entry.snapshot.last_successful_inference_at = Some(iso_now());
        entry.snapshot.provider_id = result
            .observation
            .as_ref()
            .map(|observation| bounded_diagnostic_text(&observation.provider_id))
            .or_else(|| {
                successful_attempt.map(|attempt| bounded_diagnostic_text(&attempt.provider_id))
            });
        entry.snapshot.provider_model = result.observation.as_ref().and_then(|observation| {
            observation
                .provider_model
                .as_deref()
                .map(bounded_diagnostic_text)
        });
        entry.snapshot.error_summary = None;
        entry.privacy_blocked_retry_after = None;
        true
    }

    #[cfg(test)]
    pub(crate) fn diagnostic_snapshot_for_tests(
        &self,
        session_id: &str,
    ) -> Option<crate::session_types::PeonDiagnostics> {
        self.diagnostics
            .read()
            .unwrap()
            .get(session_id)
            .map(|entry| entry.snapshot.clone())
    }

    fn last_successful_inference_at(&self, session_id: &str) -> Option<String> {
        self.diagnostics
            .read()
            .unwrap()
            .get(session_id)
            .and_then(|entry| entry.snapshot.last_successful_inference_at.clone())
    }

    fn block_attempt_privacy(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        reason: crate::privacy_authority::PeonPrivacyBlockReason,
        provider_id: Option<&str>,
        provider_model: Option<&str>,
    ) -> bool {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return false;
        };
        if entry.attempt_generation != attempt.generation
            || entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight
        {
            return false;
        }
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Blocked;
        entry.snapshot.reason = Some(reason.code().to_string());
        entry.snapshot.error_summary = None;
        entry.snapshot.provider_id = provider_id.map(bounded_diagnostic_text);
        entry.snapshot.provider_model = provider_model.map(bounded_diagnostic_text);
        entry.privacy_blocked_retry_after =
            Some(tokio::time::Instant::now() + PEON_PRIVACY_BLOCKED_RETRY_INTERVAL);
        true
    }

    fn discard_attempt_privacy_after_send(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        previous_last_success: Option<String>,
        provider_id: Option<&str>,
        provider_model: Option<&str>,
    ) -> bool {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return false;
        };
        if entry.attempt_generation != attempt.generation
            || !matches!(
                entry.snapshot.scheduler_state,
                crate::session_types::PeonSchedulerState::InFlight
                    | crate::session_types::PeonSchedulerState::Completed
            )
        {
            return false;
        }
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Blocked;
        entry.snapshot.reason = Some(
            crate::privacy_authority::PeonPrivacyBlockReason::DiscardedAfterSend
                .code()
                .to_string(),
        );
        entry.snapshot.last_successful_inference_at = previous_last_success;
        entry.snapshot.error_summary = None;
        entry.snapshot.provider_id = provider_id.map(bounded_diagnostic_text);
        entry.snapshot.provider_model = provider_model.map(bounded_diagnostic_text);
        entry.privacy_blocked_retry_after =
            Some(tokio::time::Instant::now() + PEON_PRIVACY_BLOCKED_RETRY_INTERVAL);
        true
    }

    fn privacy_blocked_in_backoff(
        &self,
        now: tokio::time::Instant,
    ) -> std::collections::HashSet<String> {
        self.diagnostics
            .read()
            .unwrap()
            .iter()
            .filter_map(|(id, entry)| {
                (entry.snapshot.scheduler_state
                    == crate::session_types::PeonSchedulerState::Blocked
                    && entry
                        .privacy_blocked_retry_after
                        .is_some_and(|until| now < until))
                .then(|| id.clone())
            })
            .collect()
    }

    pub(crate) fn clear_privacy_blocked_backoff(&self) {
        let mut diagnostics = self.diagnostics.write().unwrap();
        for entry in diagnostics.values_mut() {
            entry.privacy_blocked_retry_after = None;
        }
    }

    fn fail_attempt(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        reason: &str,
        error: &str,
        provider_id: Option<&str>,
        provider_model: Option<&str>,
    ) -> bool {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return false;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return false;
        };
        if entry.attempt_generation != attempt.generation
            || entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight
        {
            return false;
        }
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Failed;
        entry.snapshot.reason = Some(bounded_diagnostic_text(reason));
        entry.snapshot.error_summary = Some(bounded_error_summary(error));
        entry.snapshot.provider_id = provider_id.map(bounded_diagnostic_text);
        entry.snapshot.provider_model = provider_model.map(bounded_diagnostic_text);
        entry.privacy_blocked_retry_after = None;
        true
    }

    #[cfg(test)]
    fn timeout_attempt(&self, session_id: &str, attempt: &PeonDiagnosticAttempt) {
        self.timeout_attempt_with_context(session_id, attempt, None);
    }

    fn timeout_attempt_with_context(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        provider_failure: Option<&ProviderFailureContext>,
    ) {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return;
        };
        if entry.attempt_generation != attempt.generation
            || entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight
        {
            return;
        }
        entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Failed;
        entry.snapshot.reason = Some("timeout".to_string());
        entry.snapshot.error_summary = Some("provider inference timed out".to_string());
        entry.snapshot.provider_id = provider_failure
            .and_then(|failure| failure.provider_id.as_deref())
            .map(bounded_diagnostic_text);
        entry.snapshot.provider_model = provider_failure
            .and_then(|failure| failure.provider_model.as_deref())
            .map(bounded_diagnostic_text);
        self.in_flight.write().unwrap().remove(session_id);
    }

    #[cfg(test)]
    fn finish_attempt(&self, session_id: &str, attempt: &PeonDiagnosticAttempt) {
        let mut leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return;
        };
        if entry.attempt_generation != attempt.generation {
            return;
        }
        self.in_flight.write().unwrap().remove(session_id);
        leases.remove(session_id);
    }

    fn cleanup_attempt(&self, session_id: &str, attempt: &PeonDiagnosticAttempt) {
        let mut leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let was_in_flight = match diagnostics.get(session_id) {
            None => {
                self.in_flight.write().unwrap().remove(session_id);
                leases.remove(session_id);
                return;
            }
            Some(entry) if entry.attempt_generation == attempt.generation => {
                entry.snapshot.scheduler_state == crate::session_types::PeonSchedulerState::InFlight
            }
            Some(_) => return,
        };
        self.in_flight.write().unwrap().remove(session_id);
        leases.remove(session_id);
        if was_in_flight {
            diagnostics.remove(session_id);
        }
    }

    fn mark_idle(&self, session_id: &str, reason: &str) {
        let leases = diagnostic_leases().lock().unwrap();
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = self.diagnostic_entry(&mut diagnostics, &leases, session_id) else {
            return;
        };
        if entry.snapshot.scheduler_state != crate::session_types::PeonSchedulerState::InFlight {
            if matches!(
                entry.snapshot.scheduler_state,
                crate::session_types::PeonSchedulerState::Failed
                    | crate::session_types::PeonSchedulerState::Blocked
            ) {
                entry.snapshot.clear_failure_context();
            }
            entry.snapshot.scheduler_state = crate::session_types::PeonSchedulerState::Idle;
            entry.snapshot.reason = Some(reason.to_string());
            entry.privacy_blocked_retry_after = None;
        }
    }

    fn refresh_observation_count(
        &self,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
        count: Option<usize>,
    ) {
        let leases = diagnostic_leases().lock().unwrap();
        if leases.get(session_id) != Some(&(attempt.generation, attempt.runtime_identity.clone())) {
            return;
        }
        let mut diagnostics = self.diagnostics.write().unwrap();
        let Some(entry) = diagnostics.get_mut(session_id) else {
            return;
        };
        if entry.attempt_generation == attempt.generation {
            entry.snapshot.observation_count = count;
        }
    }
}

#[derive(Clone, Copy)]
enum InferenceMode {
    Output,
    InputLabel,
}

fn output_inference_is_current(
    captured_generation: u64,
    captured_min_revision: u64,
    current_generation: u64,
    current_min_revision: u64,
) -> bool {
    captured_generation == current_generation && captured_min_revision == current_min_revision
}

fn apply_output_label_update(context: &AttemptContextView, label_update: (String, u64)) {
    let (_, captured_epoch) = label_update;
    let label_epochs = context.state.peon.label_epochs.read().unwrap();
    if label_epochs.get(context.session_id()).copied().unwrap_or(0) != captured_epoch {
        return;
    }
    let workspace = context.state.workspace.lock().unwrap();
    let Some(label) = workspace
        .as_ref()
        .and_then(|ws| ws.metadata.read_session(context.session_id()))
        .map(|meta| meta.label)
    else {
        return;
    };
    let mut sessions = context.state.sessions.lock().unwrap();
    if let Some(handle) = sessions
        .get_mut(context.session_id())
        .filter(|handle| context.is_current_with_session(handle))
    {
        handle.info.label = label;
    }
}

pub(crate) async fn peon_loop(state: Arc<AppState>) {
    peon_loop_until(
        state,
        std::future::pending::<()>(),
        #[cfg(test)]
        |_, _| {},
    )
    .await;
}

async fn shutdown_inference_tasks(
    inference_tasks: &mut tokio::task::JoinSet<()>,
    cancellation: &AtomicBool,
) {
    cancellation.store(true, Ordering::SeqCst);
    let drain = async { while inference_tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(PEON_SHUTDOWN_DRAIN_TIMEOUT, drain)
        .await
        .is_err()
    {
        tracing::warn!("peon shutdown timed out while waiting for inference tasks; aborting them");
        inference_tasks.abort_all();
    }
}

#[cfg(test)]
pub(crate) async fn run_single_peon_pass_for_tests(
    state: Arc<AppState>,
    before_output_persist: impl Fn(&Arc<AppState>, &str) + Clone + Send + Sync + 'static,
) {
    let mut inference_tasks = tokio::task::JoinSet::new();
    let slots = observation_slots();
    let cancellation = Arc::new(AtomicBool::new(false));
    let mut pending_output: HashMap<String, PendingOutputObservation> = HashMap::new();
    for prepared in prepare_peon_attempts(&state, &mut pending_output, &cancellation, || {}) {
        spawn_prepared_peon_attempt(
            &mut inference_tasks,
            slots.clone(),
            prepared,
            before_output_persist.clone(),
        );
    }
    while inference_tasks.join_next().await.is_some() {}
}

fn requeue_privacy_blocked_label_hint(context: &AttemptContextView, hint: crate::LabelHint) {
    let state = context.state();
    let session_id = context.session_id();
    let epochs = state.peon.label_epochs.read().unwrap();
    if epochs.get(session_id).copied().unwrap_or(0) != hint.epoch {
        return;
    }
    if !context.is_current() {
        return;
    }
    let mut hints = state.peon.label_hint.write().unwrap();
    hints.entry(session_id.to_string()).or_insert(hint);
    drop(hints);
    state
        .peon
        .label_pending
        .write()
        .unwrap()
        .insert(session_id.to_string());
}

/// The claimed slot follows the prepared attempt, including cancellation and
/// early exits. Dropping an uncompleted claim consumes it without a retry.
struct PendingEvaluationCapture {
    state: Arc<AppState>,
    scope: Scope,
    claim: Claim,
}

impl PendingEvaluationCapture {
    fn claim(context: &AttemptContextView, range: &PeonOutputCaptureIdentity) -> Option<Self> {
        let state = context.state();
        let owner = &state.peon.evaluation_capture;
        let (id, scope) = owner
            .armed_for_output(context.session_id(), context.attempt().generation)
            .ok()??;
        let claim = context
            .with_current_capture_scope(&scope, range, || {
                owner
                    .claim_output(&scope, id, context.attempt(), range)
                    .ok()
            })
            .flatten();
        let Some(claim) = claim else {
            let _ = owner.revoke(id);
            return None;
        };
        Some(Self {
            state: state.clone(),
            scope,
            claim,
        })
    }

    fn publish(
        &self,
        context: &AttemptContextView,
        range: &PeonOutputCaptureIdentity,
        outcome: &crate::privacy_authority::PeonGuardedOutcome,
        rows: &[String],
    ) {
        let _ = outcome.with_capture_output_for_scope(&self.state, &self.scope, rows, |output| {
            context.with_current_capture_scope(&self.scope, range, || {
                self.state.peon.evaluation_capture.complete_success(
                    &self.scope,
                    &self.claim,
                    output,
                )
            })
        });
    }
}

impl Drop for PendingEvaluationCapture {
    fn drop(&mut self) {
        // A successful completion is already Ready; complete_unavailable only
        // accepts the still-claimed slot, so it cannot erase a ready packet.
        let _ = self.state.peon.evaluation_capture.complete_unavailable(
            &self.scope,
            &self.claim,
            Unavailable::DispatchUnavailable,
        );
    }
}

// Keep the current attention rather than promoting a finished turn from PTY output.
fn preserve_background_work(inf: &mut peon::PeonInference) {
    if matches!(
        inf.observed_status.as_deref(),
        Some("idle" | "done" | "stale")
    ) && inf.needs_user_input != Some(true)
        && inf
            .detected_question
            .as_deref()
            .is_none_or(|q| q.trim().is_empty())
    {
        inf.observed_status = None;
    }
}

fn observation_slots() -> Arc<tokio::sync::Semaphore> {
    Arc::new(tokio::sync::Semaphore::new(2))
}

fn spawn_prepared_peon_attempt(
    inference_tasks: &mut tokio::task::JoinSet<()>,
    slots: Arc<tokio::sync::Semaphore>,
    prepared: PreparedPeonAttempt,
    #[cfg(test)] before_output_persist: impl Fn(&Arc<AppState>, &str) + Clone + Send + Sync + 'static,
) {
    let PreparedPeonAttempt {
        attempt_context,
        mode,
        hint,
        output_snapshot,
        output_cols,
        output_boundary,
        captured_title_epoch,
        evaluation_capture,
    } = prepared;
    if !attempt_context.is_current() {
        return;
    }
    let output_snapshot = hint
        .as_ref()
        .map(|h| vec![format!("[User input]: {}", h.text)])
        .unwrap_or_else(|| peon::rejoin_hard_wrapped_lines(&output_snapshot, output_cols));
    inference_tasks.spawn(async move {
        // Queue outside provider timeouts and all session locks. Each session
        // already owns at most one attempt, including while queued.
        let Ok(permit) = slots.acquire_owned().await else {
            return;
        };
        if !attempt_context.is_current() {
            return;
        }
        let id = attempt_context.session_id().to_string();
        let provider_state = attempt_context.state().clone();
        if let Some(range) = &output_boundary {
            let sessions = provider_state.sessions.lock().unwrap();
            if !sessions
                .get(&id)
                .is_some_and(|handle| range.is_current_for(&handle.runtime))
            {
                return;
            }
        }
        if let Some(label) = &hint {
            let epochs = provider_state.peon.label_epochs.read().unwrap();
            if epochs.get(&id).copied().unwrap_or(0) != label.epoch {
                return;
            }
        }
        if !provider_state
            .peon
            .mark_dispatched(&id, attempt_context.attempt())
        {
            return;
        }
        provider_state.updates.status_changed();
        let provider_output = output_snapshot.clone();
        let title_hint = hint.clone();
        let applied_provider = provider_state.providers.get_applied();
        let provider_failure = ProviderFailureContext {
            provider_id: applied_provider.provider.clone(),
            provider_model: applied_provider.model.clone(),
        };
        let attempt_cancel = Arc::new(AtomicBool::new(false));
        let _cancel_guard = CancelOnDrop(attempt_cancel.clone());
        let task_cancel = attempt_cancel.clone();
        let shutdown_cancel = attempt_context.cancellation_flag();
        let caller_view = attempt_context.view();
        let capture_requested = evaluation_capture.is_some();
        let prompt_turn = output_boundary.as_ref().and_then(|_| {
            let mut sessions = provider_state.sessions.lock().ok()?;
            let handle = sessions.get_mut(&id)?;
            let completed = crate::next_prompt::begin(handle);
            if capture_requested || crate::next_prompt::sensitive(&output_snapshot) {
                return None;
            }
            completed
        });
        let mut provider_task = tokio::task::spawn_blocking(move || {
            // A cancelled async waiter cannot release capacity while its
            // blocking provider still owns a child or prepares an image.
            let _permit = permit;
            let control = providers::InferenceControl::new(
                std::time::Instant::now() + std::time::Duration::from_secs(120),
                task_cancel,
            );
            let caller_valid = move || caller_view.is_current();
            if let Some(hint) = title_hint {
                crate::privacy_authority::run_peon_title_for_caller(
                    &provider_state,
                    &hint.text,
                    &hint.context,
                    applied_provider,
                    Some(control),
                    caller_valid,
                )
            } else if capture_requested {
                crate::privacy_authority::run_peon_output_for_capture(
                    &provider_state,
                    &provider_output,
                    applied_provider,
                    None,
                    Some(control),
                    caller_valid,
                )
            } else {
                crate::privacy_authority::run_peon_output_for_caller(
                    &provider_state,
                    &provider_output,
                    applied_provider,
                    None,
                    Some(control),
                    caller_valid,
                )
            }
        });
        let shutdown_wait = async {
            while !shutdown_cancel.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        let guarded_outcome = tokio::select! {
            res = &mut provider_task => match res {
                Ok(outcome) => outcome,
                Err(error) => {
                    tracing::warn!("peon inference task failed");
                    attempt_context.fail("provider_task_failed", &error.to_string(), None);
                    return;
                }
            },
            _ = shutdown_wait => {
                attempt_cancel.store(true, Ordering::Release);
                let _ = provider_task.await;
                return;
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(120)) => {
                attempt_cancel.store(true, Ordering::Release);
                tracing::warn!("peon inference timed out");
                attempt_context.timeout(Some(&provider_failure));
                let _ = provider_task.await;
                return;
            }
        };

        if guarded_outcome.cancelled || !attempt_context.is_current() {
            return;
        }

        if let Some(block_reason) = guarded_outcome.blocked {
            attempt_context.block_privacy(block_reason, Some(&provider_failure));
            if matches!(mode, InferenceMode::InputLabel) {
                if let Some(hint) = hint {
                    requeue_privacy_blocked_label_hint(&attempt_context.view(), hint);
                }
            }
            return;
        }

        let provider_result = &guarded_outcome.run_result;
        if prompt_turn.is_some() {
            tracing::debug!(
                candidate = provider_result
                    .inference
                    .as_ref()
                    .is_some_and(|inf| inf.prompt_suggestion.is_some()),
                "Next Prompt completed-turn observation"
            );
        }
        let previous_last_success = attempt_context
            .state()
            .peon
            .last_successful_inference_at(&id);

        if provider_result.inference.is_some() {
            if !attempt_context.complete(provider_result) {
                return;
            }
        } else {
            if !attempt_context.is_current() {
                return;
            }
            // Use the selection captured at dispatch. Restoration can finish
            // while this attempt runs, and an applied provider can also skip work.
            if provider_failure.provider_id.is_none() {
                attempt_context.fail("provider_not_applied", "No Peon provider applied", None);
            } else {
                attempt_context.fail(
                    "provider_exhausted",
                    &provider_error_summary(provider_result),
                    Some(&provider_failure_context(provider_result)),
                );
            }
        }

        // The blocking post-processing task may outlive this JoinSet task
        // when shutdown has to abort its bounded drain. Keep the existing
        // runtime/attempt identity guards in the persistence methods and
        // also make the detached path cooperatively cancel before every
        // side effect it can still reach.
        let post_context = attempt_context.view();
        let _ = tokio::task::spawn_blocking(move || {
            let state_clone = post_context.state().clone();
            let id = post_context.session_id().to_string();
            if !post_context.is_current() {
                return;
            }
            if let (Some(capture), Some(range)) = (evaluation_capture, output_boundary.as_ref()) {
                capture.publish(&post_context, range, &guarded_outcome, &output_snapshot);
            }
            let provider_result = guarded_outcome.run_result;
            let privacy_admission = guarded_outcome.admission;
            if matches!(mode, InferenceMode::InputLabel) {
                if let Some(inference) = provider_result.inference {
                    let receipt = privacy_admission.map(Arc::new);
                    let admitted = move || {
                        receipt.as_ref().is_none_or(|receipt| {
                            receipt.revalidate_for_publication(&state_clone).is_ok()
                        })
                    };
                    let discard = |hint: Option<crate::LabelHint>| {
                        post_context
                            .discard_for_privacy(previous_last_success, Some(&provider_failure));
                        if let Some(hint) = hint {
                            requeue_privacy_blocked_label_hint(&post_context, hint);
                        }
                    };
                    if !admitted() {
                        return discard(hint);
                    }
                    if let Some(label) = inference
                        .summary
                        .map(|summary| summary.chars().take(100).collect::<String>())
                        .filter(|label| !label.trim().is_empty())
                        .filter(|label| {
                            hint.as_ref()
                                .is_some_and(|hint| peon::is_usable_input_label(label, &hint.text))
                        })
                    {
                        if post_context.is_current() {
                            if let Some(hint) = hint {
                                let refused = Arc::new(AtomicBool::new(false));
                                let seen = refused.clone();
                                crate::session_application::SessionApplication::new(
                                    post_context.state().clone(),
                                )
                                .persist_admitted_input_label(
                                    &post_context,
                                    label,
                                    hint.epoch,
                                    hint.from_initial_prompt,
                                    !hint.context.is_empty(),
                                    move || {
                                        let admitted = admitted();
                                        seen.store(!admitted, Ordering::Release);
                                        admitted
                                    },
                                );
                                if refused.load(Ordering::Acquire) {
                                    discard(Some(hint));
                                }
                            }
                        }
                    }
                }
                return;
            }
            if !post_context.is_current() {
                return;
            }
            let Some(capture) = output_boundary.as_ref() else {
                return;
            };
            let captured_revision = capture.last_revision;
            let session_flags = {
                let sessions = post_context.state().sessions.lock().unwrap();
                sessions.get(&id).and_then(|handle| {
                    capture.is_current_for(&handle.runtime).then_some((
                        handle
                            .runtime
                            .claude_background
                            .active(std::time::Instant::now()),
                        handle.active_work_hook
                            || handle.runtime.terminal_status_active
                            || handle.runtime.claude_native,
                        handle.runtime.claude_native,
                        handle
                            .info
                            .harness_id
                            .as_deref()
                            .or(handle.info.harness.as_deref())
                            == Some("claude-code"),
                    ))
                })
            };
            let Some((background_work, active_work_hook, native_claude, is_claude)) = session_flags
            else {
                return;
            };
            if !post_context.is_current() {
                return;
            }
            let mut inference = provider_result.inference;
            if let Some(inf) = inference.as_mut().filter(|_| native_claude) {
                inf.observed_status = None;
                inf.needs_user_input = None;
                inf.detected_question = None;
                inf.suggested_options = None;
                inf.capacity_hints = None;
                inf.harness_session_id = None;
                inf.prompt_suggestion = None;
            } else if let Some(inf) = inference.as_mut().filter(|_| is_claude && background_work) {
                preserve_background_work(inf);
            }
            let now_iso = iso_now();

            // Check terminal status before moving inference below
            let reached_terminal = !native_claude
                && matches!(
                    inference
                        .as_ref()
                        .and_then(|inf| inf.observed_status.as_deref()),
                    Some("done" | "idle" | "stale")
                );

            let mut output_range_completed = false;
            let mut accepted_observation = false;
            if let Some(inf) = inference.as_mut() {
                if is_claude {
                    inf.discard_replayed_claude_prompt(&output_snapshot);
                }
                // Active-hook sessions are hook-authoritative for the working
                // transition specifically: Peon may still persist summary/label/
                // etc, but must not be the one to flip observed_status to working
                // out from under the fail-closed hook contract (mirrors the
                // synchronous PTY-output fallback's own active_work_hook gate).
                if active_work_hook && inf.observed_status.as_deref() == Some("working") {
                    inf.observed_status = None;
                }
            }
            let history_summary = inference.as_ref().and_then(|inf| {
                peon::work_history_summary(&output_snapshot, inf.summary.as_deref())
            });
            #[cfg(test)]
            before_output_persist(&state_clone, &id);
            if privacy_admission
                .as_ref()
                .is_some_and(|receipt| receipt.revalidate_for_publication(&state_clone).is_err())
            {
                post_context.discard_for_privacy(previous_last_success, Some(&provider_failure));
                return;
            }
            let Some(persistence) =
                crate::session_application::SessionApplication::new(state_clone.clone())
                    .persist_peon_observation(
                        &post_context,
                        capture,
                        inference.as_ref(),
                        provider_result.observation.as_ref(),
                        history_summary.as_deref(),
                        &now_iso,
                    )
            else {
                return;
            };
            if !post_context.is_current() {
                return;
            }
            let inference_persisted = persistence.inference_persisted;
            if inference_persisted && peon::has_title_context(&output_snapshot) {
                if let Some(capture) = output_boundary.as_ref() {
                    crate::session_application::SessionApplication::new(state_clone.clone())
                        .queue_contextual_title(
                            &post_context,
                            capture,
                            captured_title_epoch,
                            &output_snapshot,
                        );
                }
            }
            let permanent_hold = persistence.permanent_hold;
            let label_update = persistence.label_update;
            let captured_workspace_path = persistence.workspace_path;
            if let Some(inf) = inference.as_ref() {
                if let Some(capture) = output_boundary.as_ref() {
                    if !post_context.is_current() {
                        return;
                    }
                    if privacy_admission.as_ref().is_some_and(|receipt| {
                        receipt.revalidate_for_publication(&state_clone).is_err()
                    }) {
                        post_context
                            .discard_for_privacy(previous_last_success, Some(&provider_failure));
                        return;
                    }
                    let result =
                        crate::session_application::SessionApplication::new(state_clone.clone())
                            .record_peon_workflow_observations(
                                captured_workspace_path.as_deref(),
                                &post_context,
                                &crate::session_application::PeonObservationOutputRange {
                                    runtime_instance_id: capture.runtime_instance_id.clone(),
                                    run_generation: capture.run_generation,
                                    first_revision: capture.first_revision,
                                    last_revision: capture.last_revision,
                                },
                                &output_snapshot,
                                &inf.workflow_observations,
                            );
                    accepted_observation = result.accepted_observation;
                    output_range_completed = result.output_range_completed;
                }
            }

            if accepted_observation && post_context.is_current() {
                crate::taskmaster::evaluator::schedule_evaluation(state_clone.clone());
            }
            if !post_context.is_current() {
                return;
            }
            if output_range_completed {
                if let Some(capture) = output_boundary {
                    if let Some(handle) = state_clone.sessions.lock().unwrap().get_mut(&id) {
                        if capture.is_current_for(&handle.runtime)
                            && post_context.is_current_with_session(handle)
                        {
                            if inference_persisted {
                                let candidate = inference.and_then(|inf| inf.prompt_suggestion);
                                crate::next_prompt::finish(
                                    handle,
                                    prompt_turn,
                                    capture.last_revision,
                                    candidate,
                                    privacy_admission,
                                );
                            }
                            // A skipped write leaves the output unread so the next pass
                            // sends it again, a few times. A permanent hold never retries.
                            let retry_skipped_write = !inference_persisted
                                && !permanent_hold
                                && handle.runtime.peon_write_skipped(capture.last_revision);
                            if !retry_skipped_write {
                                handle.runtime.min_peon_output_revision = capture.last_revision;
                            }
                            if inference_persisted || permanent_hold {
                                handle.runtime.peon_write_settled();
                            }
                            handle.runtime.peon_output_capture = None;
                        }
                    }
                }
            }
            if output_range_completed {
                let observation_count =
                    state_clone
                        .workspace
                        .lock()
                        .unwrap()
                        .as_ref()
                        .and_then(|workspace| {
                            workspace
                                .workflow_observations
                                .session_observation_count(&id)
                                .ok()
                        });
                post_context.refresh_observation_count(observation_count);
            }
            if let Some(label) = label_update {
                if post_context.is_current() {
                    apply_output_label_update(&post_context, label);
                }
            }

            if !post_context.is_current() {
                return;
            }
            let sessions = state_clone.sessions.lock().unwrap();
            if !sessions
                .get(&id)
                .is_some_and(|handle| post_context.is_current_with_session(handle))
            {
                drop(sessions);
                return;
            }
            state_clone
                .peon
                .last_inference
                .write()
                .unwrap()
                .insert(id.clone(), now_iso);

            // A final response can arrive while a working snapshot is being
            // analyzed. Leave its timestamp intact for the next ordinary pass.
            if inference_persisted
                && output_range_completed
                && sessions[&id].output_buffer.has_after(captured_revision)
            {
                return;
            }

            // Three scheduling outcomes:
            // 1. Persisted + terminal: don't update last_output; lifecycle change removes session.
            // 2. Permanent hold (user source) + terminal: remove from pool entirely; new PTY
            //    output via terminal_runtime re-adds when the session becomes active again.
            // 3. A persisted non-terminal inference waits for new terminal output. A
            //    failed write or transient hold remains eligible for retry.
            if reached_terminal && inference_persisted {
                // outcome 1: leave last_output unchanged
            } else if reached_terminal && permanent_hold {
                state_clone.peon.last_output.write().unwrap().remove(&id);
            } else if inference_persisted {
                state_clone.peon.last_output.write().unwrap().remove(&id);
            } else {
                state_clone
                    .peon
                    .last_output
                    .write()
                    .unwrap()
                    .insert(id.clone(), tokio::time::Instant::now());
            }
            drop(sessions);
        })
        .await;
    });
}

#[cfg(test)]
pub(crate) async fn peon_loop_for_test(
    state: Arc<AppState>,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) {
    peon_loop_until(
        state,
        async {
            let _ = shutdown.await;
        },
        |_, _| {},
    )
    .await;
}

struct PreparedPeonAttempt {
    attempt_context: AttemptContext,
    mode: InferenceMode,
    hint: Option<crate::LabelHint>,
    output_snapshot: Vec<String>,
    output_cols: u16,
    output_boundary: Option<PeonOutputCaptureIdentity>,
    captured_title_epoch: u64,
    evaluation_capture: Option<PendingEvaluationCapture>,
}

fn prepare_peon_attempts(
    state: &Arc<AppState>,
    pending_output: &mut HashMap<String, PendingOutputObservation>,
    cancellation: &Arc<AtomicBool>,
    #[cfg(test)] after_selection: impl FnOnce(),
) -> Vec<PreparedPeonAttempt> {
    // Forget/retention/workspace replacement hold this same fence through
    // cleanup. Only admitted, identity-owned attempts may escape this scope.
    let _projection =
        state.lock_projection_fence(crate::input_fence_metrics::FenceHolder::BackgroundRuntime);
    let interval = state.peon.config.interval_secs;
    let mut prepared = Vec::new();
    let now = tokio::time::Instant::now();
    let deadline = now - std::time::Duration::from_secs(interval);

    // Sessions with a pending label inference (input-triggered, no debounce)
    let pending: Vec<String> = state.peon.label_pending.write().unwrap().drain().collect();

    // Prefer quiet output, but bound the wait when terminal redraws or
    // continuous work keep resetting last_output. Track the evidence boundary,
    // not the latest chunk, so new input/resume cannot inherit an old deadline.
    let privacy_blocked = state.peon.privacy_blocked_in_backoff(now);
    let mut candidates: Vec<(String, InferenceMode)> = {
        // Settlement may hold sessions while writing output/lease tracking.
        // Never wait for sessions while retaining either Peon map guard.
        let last_output = state.peon.last_output.read().unwrap().clone();
        let in_flight = state.peon.in_flight.read().unwrap().clone();
        let mut sessions = state.sessions.lock().unwrap();
        pending_output.retain(|id, pending| {
            last_output.contains_key(id)
                && sessions.get(id).is_some_and(|handle| {
                    handle.info.lifecycle_phase == "active"
                        && handle.runtime.identity() == pending.runtime_identity
                        && handle.runtime.next_prompt.input_revision() == pending.input_generation
                        && handle.runtime.min_peon_output_revision == pending.min_revision
                        && handle.output_buffer.has_after(pending.min_revision)
                })
        });

        last_output
            .iter()
            .filter_map(|(id, &last_chunk)| {
                let handle = sessions.get_mut(id)?;
                if handle.info.lifecycle_phase != "active"
                    || in_flight.contains(id)
                    || privacy_blocked.contains(id)
                    || !handle
                        .output_buffer
                        .has_after(handle.runtime.min_peon_output_revision)
                {
                    return None;
                }
                let pending =
                    pending_output
                        .entry(id.clone())
                        .or_insert_with(|| PendingOutputObservation {
                            runtime_identity: handle.runtime.identity(),
                            input_generation: handle.runtime.next_prompt.input_revision(),
                            min_revision: handle.runtime.min_peon_output_revision,
                            since: now,
                        });
                // Never create a new observation or bypass admission. Only
                // shorten the debounce on already queued, unconsumed output.
                (last_chunk <= deadline
                    || (now.duration_since(last_chunk) >= std::time::Duration::from_secs(1)
                        && handle.runtime.peon_output_capture.is_none()
                        && crate::next_prompt::expedite(handle))
                    || now.duration_since(pending.since)
                        >= MAX_OUTPUT_OBSERVATION_WAIT
                            .max(std::time::Duration::from_secs(interval)))
                .then(|| (id.clone(), InferenceMode::Output))
            })
            .collect()
    };

    #[cfg(test)]
    after_selection();

    for (session_id, _) in &candidates {
        state.peon.mark_candidate(session_id);
        state.updates.status_changed();
    }

    for id in pending {
        if !state.sessions.lock().unwrap().contains_key(&id) {
            continue;
        }
        if privacy_blocked.contains(&id) {
            // Defer pending label inference while this session is in privacy
            // backoff so typing or scheduler ticks do not re-trigger blocked
            // dispatches, while keeping still-current work queued for approval.
            if state.peon.label_hint.read().unwrap().contains_key(&id) {
                state.peon.label_pending.write().unwrap().insert(id);
            }
            continue;
        }
        if !state.peon.in_flight.read().unwrap().contains(&id)
            && !candidates
                .iter()
                .any(|(candidate_id, _)| candidate_id == &id)
        {
            candidates.push((id, InferenceMode::InputLabel));
        } else {
            // Can't schedule this tick (already in flight, or this
            // session already has a same-tick Output candidate) — put it
            // back rather than dropping the one-shot request entirely.
            state.peon.label_pending.write().unwrap().insert(id);
        }
    }

    for (session_id, mode) in candidates {
        if matches!(mode, InferenceMode::Output) {
            pending_output.remove(&session_id);
        }
        {
            let mut in_flight = state.peon.in_flight.write().unwrap();
            if !in_flight.insert(session_id.clone()) {
                continue;
            }
        }

        let captured_title_epoch = state
            .peon
            .label_epochs
            .read()
            .unwrap()
            .get(&session_id)
            .copied()
            .unwrap_or(0);
        let (output_snapshot, output_boundary, output_cols) = {
            let mut sessions = state.sessions.lock().unwrap();
            match sessions.get_mut(&session_id) {
                Some(handle) => match mode {
                    InferenceMode::Output => {
                        let cols = handle.runtime.last_cols;
                        let capture_is_current = handle
                            .runtime
                            .peon_output_capture
                            .as_ref()
                            .is_some_and(|capture| {
                                output_inference_is_current(
                                    capture.input_generation,
                                    capture.min_revision,
                                    handle.runtime.next_prompt.input_revision(),
                                    handle.runtime.min_peon_output_revision,
                                )
                            });
                        if !capture_is_current {
                            handle.runtime.peon_output_capture = None;
                        }
                        if handle.runtime.peon_output_capture.is_none() {
                            handle.runtime.peon_output_capture = handle
                                .output_buffer
                                .snapshot_after_with_revisions(
                                    handle.runtime.min_peon_output_revision,
                                )
                                .map(|snapshot| peon::PeonOutputCapture {
                                    lines: snapshot.lines,
                                    input_generation: handle.runtime.next_prompt.input_revision(),
                                    min_revision: handle.runtime.min_peon_output_revision,
                                    first_revision: snapshot.first_revision,
                                    last_revision: snapshot.last_revision,
                                    runtime_instance_id: handle.runtime.runtime_instance_id.clone(),
                                });
                        }
                        handle
                            .runtime
                            .peon_output_capture
                            .clone()
                            .map(|capture| {
                                (
                                    capture.lines.clone(),
                                    Some(PeonOutputCaptureIdentity {
                                        input_generation: capture.input_generation,
                                        min_revision: capture.min_revision,
                                        first_revision: capture.first_revision,
                                        last_revision: capture.last_revision,
                                        runtime_instance_id: capture.runtime_instance_id,
                                        run_generation: handle.runtime.run_generation(),
                                    }),
                                    cols,
                                )
                            })
                            .unwrap_or((Vec::new(), None, cols))
                    }
                    InferenceMode::InputLabel => (Vec::new(), None, 0),
                },
                None => {
                    drop(sessions);
                    state.peon.in_flight.write().unwrap().remove(&session_id);
                    continue;
                }
            }
        };

        let hint = (matches!(mode, InferenceMode::InputLabel))
            .then(|| state.peon.label_hint.write().unwrap().remove(&session_id))
            .flatten();
        if output_snapshot.is_empty() && hint.is_none() {
            state.peon.in_flight.write().unwrap().remove(&session_id);
            state.peon.mark_idle(&session_id, "no_new_silent_output");
            continue;
        }

        let state_clone = state.clone();
        let id = session_id.clone();
        let Some(runtime_identity) = output_boundary
            .as_ref()
            .map(|capture| RuntimeIdentity {
                runtime_instance_id: capture.runtime_instance_id.clone(),
                run_generation: capture.run_generation,
            })
            .or_else(|| {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(&id)
                    .map(|handle| handle.runtime.identity())
            })
        else {
            state.peon.in_flight.write().unwrap().remove(&id);
            continue;
        };
        let Some(attempt) = state.peon.begin_attempt(&id, runtime_identity) else {
            state.peon.in_flight.write().unwrap().remove(&id);
            continue;
        };
        let cancellation = cancellation.clone();
        let attempt_context = AttemptContext::new(state_clone.clone(), id, attempt, cancellation);
        let evaluation_capture = output_boundary
            .as_ref()
            .and_then(|range| PendingEvaluationCapture::claim(&attempt_context.view(), range));
        prepared.push(PreparedPeonAttempt {
            attempt_context,
            mode,
            hint,
            output_snapshot,
            output_cols,
            output_boundary,
            captured_title_epoch,
            evaluation_capture,
        });
    }
    prepared
}

fn prepare_idle_candidates(
    state: &Arc<AppState>,
    #[cfg(test)] after_selection: impl FnOnce(),
) -> Vec<(String, RuntimeGeneration)> {
    let _projection =
        state.lock_projection_fence(crate::input_fence_metrics::FenceHolder::BackgroundRuntime);
    let idle_timeout = state.peon.config.idle_timeout_secs;
    let idle_deadline = tokio::time::Instant::now() - std::time::Duration::from_secs(idle_timeout);
    let last_output = state.peon.last_output.read().unwrap().clone();

    let (silent_ids, missing_last_output_ids): (Vec<(String, RuntimeGeneration)>, Vec<String>) = {
        let sessions = state.sessions.lock().unwrap();
        let mut silent_ids = Vec::new();
        let mut missing_last_output_ids = Vec::new();

        for (id, handle) in sessions.iter() {
            // Active-hook sessions are hook-authoritative: the hook may
            // legitimately go silent on the PTY for long stretches while
            // still working, and only the hook (or process end) may
            // clear that state — this timer must not race it to idle.
            if handle.info.status != "running"
                || handle.info.lifecycle_phase != "active"
                || handle.active_work_hook
                || handle
                    .runtime
                    .claude_background
                    .active(std::time::Instant::now())
                || handle.runtime.terminal_status_active
                || handle.runtime.claude_native
                || handle
                    .info
                    .harness_id
                    .as_deref()
                    .or(handle.info.harness.as_deref())
                    == Some("antigravity")
                || crate::runtime::prompt_authority::registry().is_active(id)
                || !matches!(
                    handle.info.observed_status.as_deref(),
                    None | Some("working")
                )
            {
                continue;
            }

            match last_output.get(id) {
                Some(&t) if t <= idle_deadline => {
                    silent_ids.push((id.clone(), handle.runtime.run_generation()));
                }
                Some(_) => {}
                None => missing_last_output_ids.push(id.clone()),
            }
        }

        (silent_ids, missing_last_output_ids)
    };
    #[cfg(test)]
    after_selection();

    if !missing_last_output_ids.is_empty() {
        let now = tokio::time::Instant::now();
        let mut last_output = state.peon.last_output.write().unwrap();
        for id in missing_last_output_ids {
            // Self-heal the transient gap where a session is visible
            // as running before its startup idle timer origin exists.
            last_output.entry(id).or_insert(now);
        }
    }

    silent_ids
}

async fn peon_loop_until<F>(
    state: Arc<AppState>,
    shutdown: F,
    #[cfg(test)] before_output_persist: impl Fn(&Arc<AppState>, &str) + Clone + Send + Sync + 'static,
) where
    F: std::future::Future<Output = ()> + Send,
{
    let interval = state.peon.config.interval_secs;
    tracing::info!(interval_secs = interval, "peon started");
    tokio::pin!(shutdown);
    let mut inference_tasks = tokio::task::JoinSet::new();
    let slots = observation_slots();
    let cancellation = Arc::new(AtomicBool::new(false));
    let mut pending_output: HashMap<String, PendingOutputObservation> = HashMap::new();
    let mut capture_validation: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
            _ = &mut shutdown => {
                slots.close();
                let _ = state.peon.evaluation_capture.revoke_all();
                shutdown_inference_tasks(&mut inference_tasks, &cancellation).await;
                return;
            }
        }
        let _ = state.peon.evaluation_capture.expire();
        if capture_validation
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            capture_validation = None;
        }
        if capture_validation.is_none()
            && state
                .peon
                .evaluation_capture
                .active_scope()
                .ok()
                .flatten()
                .is_some()
        {
            // Check external/route changes without stalling ordinary Peon work.
            // At most one capture-only maintenance operation can be in flight.
            let state = state.clone();
            capture_validation = Some(tokio::task::spawn_blocking(move || {
                crate::peon_evaluation_capture::access::maintain(&state);
            }));
        }
        while inference_tasks.try_join_next().is_some() {}

        for prepared in prepare_peon_attempts(
            &state,
            &mut pending_output,
            &cancellation,
            #[cfg(test)]
            || {},
        ) {
            spawn_prepared_peon_attempt(
                &mut inference_tasks,
                slots.clone(),
                prepared,
                #[cfg(test)]
                before_output_persist.clone(),
            );
        }

        // Apply generation-checked transitions after synchronous timer preparation.
        for (id, generation) in prepare_idle_candidates(
            &state,
            #[cfg(test)]
            || {},
        ) {
            let idle_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(idle_state)
                    .apply_idle_timeout(&id, Some(generation));
            })
            .await;
        }
    }
}

#[cfg(test)]
static DIAGNOSTIC_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) struct DiagnosticTestGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for DiagnosticTestGuard {
    fn drop(&mut self) {
        match diagnostic_leases().lock() {
            Ok(mut leases) => leases.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }
}

/// A current attempt for the session's runtime, as the Peon loop would hold it.
#[cfg(test)]
pub(crate) fn begin_test_attempt(
    state: &Arc<AppState>,
    id: &str,
    runtime: RuntimeIdentity,
) -> (AttemptContext, AttemptContextView) {
    state.peon.mark_candidate(id);
    state.peon.in_flight.write().unwrap().insert(id.into());
    let attempt = state.peon.begin_attempt(id, runtime).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let context = AttemptContext::new(state.clone(), id.into(), attempt, cancelled);
    let view = context.view();
    (context, view)
}

#[cfg(test)]
pub(crate) fn diagnostic_test_guard() -> DiagnosticTestGuard {
    let lock = DIAGNOSTIC_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match diagnostic_leases().lock() {
        Ok(mut leases) => leases.clear(),
        Err(poisoned) => poisoned.into_inner().clear(),
    }
    DiagnosticTestGuard { _lock: lock }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata;
    use crate::test_support::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Mutex, RwLock};

    #[test]
    fn claude_background_ignores_blank_prompt_fields() {
        let mut inf = peon::parse_inference(r#"{"observedStatus":"idle","needsUserInput":false,"detectedQuestion":"  ","confidence":0.9}"#).unwrap();
        preserve_background_work(&mut inf);
        assert_eq!(inf.observed_status, None);
    }

    #[test]
    fn claude_background_preserves_prompts_and_errors() {
        for status in [
            "idle",
            "done",
            "stale",
            "waiting_for_input",
            "failed",
            "blocked",
        ] {
            let mut inf = peon::parse_inference(&format!(
                r#"{{"observedStatus":"{status}","confidence":0.9}}"#
            ))
            .unwrap();
            preserve_background_work(&mut inf);
            let expected = match status {
                "idle" | "done" | "stale" => None,
                _ => Some(status),
            };
            assert_eq!(inf.observed_status.as_deref(), expected);
        }
    }

    #[test]
    fn claude_background_delays_silence_timeout_until_completion() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "claude-background";
        scheduling_fixture(&state, id, false);
        state.peon.last_output.write().unwrap().insert(
            id.into(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(600),
        );
        let observe = |text: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.info.harness_id = Some("claude-code".into());
            handle.info.lifecycle_phase = "active".into();
            handle.info.observed_status = Some("working".into());
            handle
                .runtime
                .claude_background
                .observe(text, std::time::Instant::now());
        };
        observe("⏵⏵ auto mode on · 1 shell · ↓ to manage");
        assert!(prepare_idle_candidates(&state, || {}).is_empty());
        observe("⏺Background command \"Build\" completed(exitcode0)");
        assert_eq!(prepare_idle_candidates(&state, || {}).len(), 1);
    }

    fn scheduling_fixture(state: &Arc<AppState>, id: &str, timer: bool) {
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("working on the requested change".into());
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info: test_session_info(id, id, "/tmp/scheduling", "running", "now"),
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(24, 80),
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
                active_work_hook: false,
            },
        );
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        for (session_id, time) in [
            (id, "2024-01-01T00:00:00Z"),
            ("keep", "2024-02-01T00:00:00Z"),
        ] {
            ws.metadata.write_session(&test_session_metadata(
                session_id,
                session_id,
                "/tmp/scheduling",
                "ended",
                time,
                time,
            ));
        }
        if !timer {
            state.peon.last_output.write().unwrap().insert(
                id.into(),
                tokio::time::Instant::now() - std::time::Duration::from_secs(3600),
            );
            // An output candidate with a pending label must requeue that label.
            state.peon.label_pending.write().unwrap().insert(id.into());
        }
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(id.into(), "partial input".into());
        state.peon.mark_idle("keep", "no_new_silent_output");
    }

    #[test]
    fn antigravity_expired_idle_timer_is_not_selected_without_hook_activation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        scheduling_fixture(&state, "antigravity-idle-candidate", false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("antigravity-idle-candidate").unwrap();
            handle.info.harness_id = Some("antigravity".into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            handle.info.observed_status = Some("working".into());
        }
        assert!(prepare_idle_candidates(&state, || {}).is_empty());
    }

    async fn delete_scheduling_fixture(state: Arc<AppState>, deletion: u8) {
        if deletion == 0 {
            let _ = crate::session_application::SessionApplication::new(state)
                .forget_session("scheduled")
                .await;
        } else {
            {
                let workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_ref().unwrap();
                if let Some(meta) = ws.metadata.read_session("scheduled") {
                    ws.metadata
                        .organization
                        .write_at(
                            "scheduled",
                            &meta.created_at,
                            crate::session_archive::SessionState::Archived,
                            "2024-01-01T00:00:00Z",
                        )
                        .unwrap();
                }
            }
            {
                let mut config = state.retention_config.write().await;
                config.version = 2;
                config.auto_archive_after_days = 0;
                config.auto_archive_active_sessions = false;
                config.delete_archived_after_days = 1;
                config.applied = true;
            }
            let now = chrono::DateTime::parse_from_rfc3339("2024-02-01T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc);
            crate::runtime::retention::retention_cleanup_once(&state, now).await;
        }
    }

    #[tokio::test]
    async fn scheduling_cannot_recreate_tracking_across_forget_and_retention() {
        let _lease_guard = diagnostic_test_guard();
        for timer in [false, true] {
            for deletion in 0..2 {
                for failure in 0..3 {
                    let dir = tempfile::tempdir().unwrap();
                    let state = test_app_state_with_workspace(dir.path());
                    scheduling_fixture(&state, "scheduled", timer);
                    let (selected_tx, selected_rx) = std::sync::mpsc::channel();
                    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
                    let scheduling_state = state.clone();
                    let task = std::thread::spawn(move || {
                        let pause = || {
                            selected_tx.send(()).unwrap();
                            resume_rx
                                .recv_timeout(std::time::Duration::from_secs(10))
                                .unwrap();
                        };
                        if timer {
                            prepare_idle_candidates(&scheduling_state, pause);
                            Vec::new()
                        } else {
                            prepare_peon_attempts(
                                &scheduling_state,
                                &mut HashMap::new(),
                                &Arc::new(AtomicBool::new(false)),
                                pause,
                            )
                        }
                    });
                    selected_rx
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                    // Runtime exit may finish after selection. Deletion is
                    // eligible only after that exit; it uses the real owner.
                    {
                        let mut sessions = state.sessions.lock().unwrap();
                        let info = &mut sessions.get_mut("scheduled").unwrap().info;
                        info.status = "ended".into();
                        info.lifecycle = "dead".into();
                        info.lifecycle_phase = "ended".into();
                    }
                    {
                        let workspace = state.workspace.lock().unwrap();
                        let ws = workspace.as_ref().unwrap();
                        if failure == 1 {
                            let path = ws
                                .metadata
                                .root_path()
                                .join("workflow-observations/scheduled.ndjson");
                            std::fs::create_dir(path).unwrap();
                        } else if failure == 2 {
                            let path = ws.metadata.root_path().join("recommendations");
                            std::fs::remove_dir_all(&path).unwrap();
                            std::fs::write(path, "unavailable recommendations").unwrap();
                        }
                    }
                    // Force deletion before the captured writes when no fence
                    // exists. With the fence, run the opposite legal ordering.
                    // Channels control progress; no sleep decides the outcome.
                    let fenced = state.projection_lock.try_lock().is_err();
                    let mut deletion_task = None;
                    if fenced {
                        let handle = tokio::runtime::Handle::current();
                        let deleting_state = state.clone();
                        deletion_task = Some(std::thread::spawn(move || {
                            handle.block_on(delete_scheduling_fixture(deleting_state, deletion));
                        }));
                    } else {
                        delete_scheduling_fixture(state.clone(), deletion).await;
                    }
                    resume_tx.send(()).unwrap();
                    let prepared = task.join().unwrap();
                    if let Some(task) = deletion_task {
                        task.join().unwrap();
                    }
                    for prepared in prepared {
                        let result = providers::ProviderRunResult {
                            inference: peon::parse_inference(
                                r#"{"status":"blocked","confidence":0.9}"#,
                            ),
                            observation: None,
                            attempts: Vec::new(),
                            runtime: HashMap::new(),
                        };
                        assert!(!prepared.attempt_context.complete(&result));
                        assert!(!prepared.attempt_context.fail("late", "late failure", None));
                        prepared.attempt_context.timeout(None);
                        drop(prepared);
                    }
                    let workspace = state.workspace.lock().unwrap();
                    let ws = workspace.as_ref().unwrap();
                    assert!(ws.metadata.session_file_exists("keep").unwrap());
                    assert!(state.peon.diagnostics.read().unwrap().contains_key("keep"));
                    assert_eq!(
                        ws.metadata.session_file_exists("scheduled").unwrap(),
                        failure == 1
                    );
                    if failure == 1 {
                        assert_eq!(
                            state.peon.input_buf.read().unwrap()["scheduled"],
                            "partial input"
                        );
                    } else {
                        assert!(
                            !state
                                .peon
                                .diagnostics
                                .read()
                                .unwrap()
                                .contains_key("scheduled"),
                            "captured candidate recreated diagnostic"
                        );
                        assert!(
                            !state
                                .peon
                                .label_pending
                                .read()
                                .unwrap()
                                .contains("scheduled"),
                            "captured label was requeued after deletion"
                        );
                        assert!(
                            !state
                                .peon
                                .last_output
                                .read()
                                .unwrap()
                                .contains_key("scheduled"),
                            "timer recreated forgotten output tracking"
                        );
                        assert!(!state.peon.in_flight.read().unwrap().contains("scheduled"));
                        assert!(!state
                            .peon
                            .input_buf
                            .read()
                            .unwrap()
                            .contains_key("scheduled"));
                        assert!(!diagnostic_leases()
                            .lock()
                            .unwrap()
                            .contains_key("scheduled"));
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn preparation_after_forget_prunes_local_output_without_admitting_work() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        scheduling_fixture(&state, "scheduled", false);
        let runtime = state
            .sessions
            .lock()
            .unwrap()
            .remove("scheduled")
            .unwrap()
            .runtime;
        let mut pending_output = HashMap::from([(
            "scheduled".into(),
            PendingOutputObservation {
                runtime_identity: runtime.identity(),
                input_generation: runtime.next_prompt.input_revision(),
                min_revision: runtime.min_peon_output_revision,
                since: tokio::time::Instant::now(),
            },
        )]);
        crate::session_application::SessionApplication::new(state.clone())
            .forget_session("scheduled")
            .await
            .unwrap();
        let prepared = prepare_peon_attempts(
            &state,
            &mut pending_output,
            &Arc::new(AtomicBool::new(false)),
            || {},
        );
        assert!(prepared.is_empty());
        assert!(pending_output.is_empty());
        assert!(prepare_idle_candidates(&state, || {}).is_empty());
        assert!(!state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key("scheduled"));
        assert!(!state.peon.in_flight.read().unwrap().contains("scheduled"));
        assert!(!state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains("scheduled"));
        assert!(!state
            .peon
            .last_output
            .read()
            .unwrap()
            .contains_key("scheduled"));
    }

    #[tokio::test]
    async fn next_prompt_focus_preserves_queued_output() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "prompt-focus-queue";
        scheduling_fixture(&state, id, false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime.peon_output_revision = handle.output_buffer.revision();
        }
        let queued_at = state.peon.last_output.read().unwrap()[id];
        for frame in ["\x1b[O", "\x1b[I"] {
            let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, frame);
        }
        assert_eq!(state.peon.last_output.read().unwrap()[id], queued_at);
        let attempts = prepare_peon_attempts(
            &state,
            &mut HashMap::new(),
            &Arc::new(AtomicBool::new(false)),
            || {},
        );
        assert_eq!(attempts.len(), 1);
        assert_eq!(
            attempts[0].output_snapshot,
            ["working on the requested change"]
        );
    }

    #[test]
    fn next_prompt_focus_preserves_in_flight_output_until_real_input() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let id = "prompt-focus-in-flight";
        let (state, context) = output_attempt_fixture(dir.path(), id);
        let capture = test_output_capture(&context.attempt().runtime_identity);
        let app = crate::session_application::SessionApplication::new(state.clone());
        let inference = peon::parse_inference(
            r#"{"confidence":0.95,"promptSuggestion":{
                "prompt":"Retry the test.","reason":"The test failed.","kind":"debug","confidence":0.9
            }}"#,
        ).unwrap();
        assert!(inference.prompt_suggestion.is_some());
        let persist = || {
            app.persist_peon_observation(
                &context.view(),
                &capture,
                Some(&inference),
                None,
                None,
                "2026-11-30T10:00:00Z",
            )
        };
        for frame in ["\x1b[O", "\x1b[I"] {
            let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, frame);
        }
        assert!(persist().is_some_and(|result| result.inference_persisted));
        let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, "x");
        assert!(persist().is_none());
    }

    #[tokio::test]
    async fn next_prompt_accelerates_only_fresh_completed_output() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_app_state_with_workspace(dir.path());
        Arc::get_mut(&mut state).unwrap().peon.config.interval_secs = 30;
        let id = "prompt-timing";
        scheduling_fixture(&state, id, true);
        let (runtime, _commands) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime = runtime;
            handle.info.attention = Some("idle".into());
            handle.info.observed_status = Some("done".into());
            handle.info.provenance.attention_source = Some("agent".into());
            handle.info.provenance.attention_updated_at = Some(crate::workspace_runtime::iso_now());
        }
        state.peon.last_output.write().unwrap().insert(
            id.into(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(2),
        );
        let mut pending = HashMap::new();
        let mut prepare = || {
            prepare_peon_attempts(
                &state,
                &mut pending,
                &Arc::new(AtomicBool::new(false)),
                || {},
            )
        };
        assert!(
            prepare().is_empty(),
            "idle alone must not accelerate a scan"
        );
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .info
            .provenance
            .attention_origin = Some("harness_hook".into());
        let attempts = prepare();
        assert_eq!(attempts.len(), 1);
        assert!(prepare().is_empty(), "never duplicate an in-flight scan");
        drop(attempts);
        assert!(
            prepare().is_empty(),
            "no accelerated retry for the same turn"
        );
    }

    #[tokio::test]
    async fn peon_candidate_and_cleanup_only_dirty_status_not_enrichment() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        scheduling_fixture(&state, "scheduled", false);
        let mut pending_output = HashMap::new();
        let (sessions_before, enrichment_before) = state.updates.status_and_enrichment_revisions();

        let prepared = prepare_peon_attempts(
            &state,
            &mut pending_output,
            &Arc::new(AtomicBool::new(false)),
            || {},
        );
        assert_eq!(prepared.len(), 1);
        let (sessions_after_candidate, enrichment_after_candidate) =
            state.updates.status_and_enrichment_revisions();
        assert_ne!(
            sessions_after_candidate, sessions_before,
            "marking a Peon candidate must wake status subscribers"
        );
        assert_eq!(
            enrichment_after_candidate, enrichment_before,
            "marking a Peon candidate must not invalidate global Git/document enrichment"
        );

        drop(prepared);
        let (sessions_after_cleanup, enrichment_after_cleanup) =
            state.updates.status_and_enrichment_revisions();
        assert_ne!(
            sessions_after_cleanup, sessions_after_candidate,
            "cleaning up a Peon attempt must wake status subscribers"
        );
        assert_eq!(
            enrichment_after_cleanup, enrichment_before,
            "cleaning up a Peon attempt must not invalidate global Git/document enrichment"
        );
    }

    #[tokio::test]
    async fn blocked_provider_does_not_hold_the_forget_fence() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_app_state_with_workspace(dir.path());
        let entered = Arc::new(Barrier::new(2));
        let released = Arc::new(Barrier::new(2));
        let settings = providers::ProviderSettingsPayload {
            providers: vec![providers::ProviderSettingsEntry {
                id: "ollama".into(),
                enabled: true,
                fallback_order: 0,
                model: None,
                default_state: providers::ProviderCapacityState::Healthy,
                override_state: None,
            }],
            ..Default::default()
        };
        let manager = providers::ProviderManager::for_tests(
            settings,
            vec![providers::FakeProvider::new("ollama")
                .stdout(r#"{"status":"working","confidence":0.9}"#)
                .with_barriers(entered.clone(), released.clone())],
        );
        manager.mark_applied_for_tests("ollama", Some("test-model"));
        Arc::get_mut(&mut state).unwrap().providers = manager;
        scheduling_fixture(&state, "scheduled", false);
        let (loop_task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::task::spawn_blocking(move || entered.wait())
            .await
            .unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let info = &mut sessions.get_mut("scheduled").unwrap().info;
            info.status = "ended".into();
            info.lifecycle = "dead".into();
            info.lifecycle_phase = "ended".into();
        }
        let (deleted_tx, deleted_rx) = std::sync::mpsc::channel();
        let deleting_state = state.clone();
        let handle = tokio::runtime::Handle::current();
        let deletion = std::thread::spawn(move || {
            let result = handle.block_on(
                crate::session_application::SessionApplication::new(deleting_state)
                    .forget_session("scheduled"),
            );
            deleted_tx.send(result).unwrap();
        });
        let deleted = tokio::task::spawn_blocking(move || {
            deleted_rx.recv_timeout(std::time::Duration::from_secs(10))
        })
        .await
        .unwrap();
        // Always release the provider, including when a bad fence scope has
        // blocked deletion, so a failed regression cannot strand its runner.
        released.wait();
        deletion.join().unwrap();
        assert!(deleted.expect("forget waited for blocked provider").is_ok());
        stop_test_peon_loop(loop_task, shutdown).await;
        assert!(!state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key("scheduled"));
        assert!(!state.peon.in_flight.read().unwrap().contains("scheduled"));
    }

    #[tokio::test]
    async fn retention_forgets_residual_peon_state_after_staged_deletion() {
        let _guard = diagnostic_test_guard();
        for fail_recommendation_cleanup in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let state = test_app_state_with_workspace(dir.path());
            let id = "expired-peon-state";
            let keep = "retained-peon-state";
            {
                let workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_ref().unwrap();
                for (session_id, time) in
                    [(id, "2024-01-01T00:00:00Z"), (keep, "2024-02-01T00:00:00Z")]
                {
                    ws.metadata.write_session(&test_session_metadata(
                        session_id,
                        session_id,
                        "/tmp/peon-retention",
                        "ended",
                        time,
                        time,
                    ));
                    ws.metadata
                        .organization
                        .write_at(
                            session_id,
                            time,
                            crate::session_archive::SessionState::Archived,
                            time,
                        )
                        .unwrap();
                }
                if fail_recommendation_cleanup {
                    // Recommendations are removed after session metadata. A
                    // failure here must still forget the deleted session.
                    let path = ws.metadata.root_path().join("recommendations");
                    std::fs::remove_dir_all(&path).unwrap();
                    std::fs::write(path, "unavailable recommendation store").unwrap();
                }
            }
            let application = crate::session_application::SessionApplication::new(state.clone());
            application.clear_ended_session_tracking(id);
            // A captured scheduler candidate can settle idle after end
            // cleanup. Forget must not rely on end having run last.
            state.peon.mark_idle(id, "no_new_silent_output");
            state.peon.mark_idle(keep, "no_new_silent_output");
            state
                .peon
                .input_buf
                .write()
                .unwrap()
                .insert(id.into(), "partial input".into());
            state
                .peon
                .reported_cwd
                .write()
                .unwrap()
                .insert(id.into(), "/tmp/old-cwd".into());
            state.peon.label_pending.write().unwrap().insert(id.into());
            {
                let mut config = state.retention_config.write().await;
                config.version = 2;
                config.auto_archive_after_days = 0;
                config.auto_archive_active_sessions = false;
                config.delete_archived_after_days = 1;
                config.applied = true;
            }
            let now = chrono::DateTime::parse_from_rfc3339("2024-02-01T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc);
            for _ in 0..2 {
                crate::runtime::retention::retention_cleanup_once(&state, now).await;
                let workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_ref().unwrap();
                assert!(!ws.metadata.session_file_exists(id).unwrap());
                assert!(ws.metadata.session_file_exists(keep).unwrap());
                assert!(
                    !state.peon.diagnostics.read().unwrap().contains_key(id),
                    "deleted session retained its diagnostic: recommendation failure={fail_recommendation_cleanup}"
                );
                assert!(state.peon.diagnostics.read().unwrap().contains_key(keep));
                assert!(!state.peon.input_buf.read().unwrap().contains_key(id));
                assert!(!state.peon.reported_cwd.read().unwrap().contains_key(id));
                assert!(!state.peon.label_pending.read().unwrap().contains(id));
            }
        }
    }

    #[test]
    fn forgotten_session_cleanup_invalidates_attempt_and_is_repeatable() {
        let _guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "forgotten-attempt";
        let identity = crate::runtime::session_runtime::SessionRuntime::detached(24, 80).identity();
        state.peon.in_flight.write().unwrap().insert(id.into());
        let attempt = state.peon.begin_attempt(id, identity).unwrap();
        let application = crate::session_application::SessionApplication::new(state.clone());
        for _ in 0..2 {
            application.clear_forgotten_session_tracking(id);
            assert!(!state.peon.diagnostic_attempt_is_current(id, &attempt));
            assert!(!state.peon.in_flight.read().unwrap().contains(id));
            assert!(!state.peon.diagnostics.read().unwrap().contains_key(id));
            assert!(!diagnostic_leases().lock().unwrap().contains_key(id));
        }
        state.peon.finish_attempt(id, &attempt);
        assert!(!state.peon.diagnostics.read().unwrap().contains_key(id));
    }

    #[test]
    fn output_inference_generation_is_stale_after_accepted_input() {
        assert!(!output_inference_is_current(4, 12, 5, 12));
    }

    #[test]
    fn contextual_title_queue_is_fenced_and_manual_title_survives_late_work() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "contextual-title-runtime";
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let identity = runtime.identity();
        let capture = PeonOutputCaptureIdentity {
            input_generation: runtime.next_prompt.input_revision(),
            min_revision: runtime.min_peon_output_revision,
            first_revision: 1,
            last_revision: 2,
            runtime_instance_id: identity.runtime_instance_id.clone(),
            run_generation: identity.run_generation,
        };
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info: test_session_info(
                    id,
                    "Fix login",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                runtime,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
                active_work_hook: false,
            },
        );
        let mut meta = test_session_metadata(
            id,
            "Fix login",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.label_source = metadata::LabelSource::TerminalInput;
        meta.last_user_input = Some("fix login redirects".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state.peon.in_flight.write().unwrap().insert(id.into());
        state.peon.mark_candidate(id);
        let attempt = state.peon.begin_attempt(id, identity).unwrap();
        let context = attempt_context(state.clone(), id, &attempt);
        let app = crate::session_application::SessionApplication::new(state.clone());
        let output = vec!["The callback drops the return URL".into()];
        let mut stale_capture = capture.clone();
        stale_capture.input_generation += 1;
        assert!(!app.queue_contextual_title(&context.view(), &stale_capture, 0, &output));
        assert!(app.queue_contextual_title(&context.view(), &capture, 0, &output));
        assert_eq!(state.peon.label_hint.read().unwrap()[id].context, output);
        assert!(app.persist_input_label(
            &context.view(),
            "Repair login return URLs".into(),
            0,
            false,
            true
        ));
        assert!(!app.queue_contextual_title(&context.view(), &capture, 0, &output));
        app.session_title(
            id,
            &dir.path().canonicalize().unwrap().display().to_string(),
            crate::session_application::TitleAction::Set,
            Some("My auth task".into()),
        )
        .unwrap();
        assert!(!app.persist_input_label(
            &context.view(),
            "Late inferred name".into(),
            0,
            false,
            true
        ));
        assert!(!app.queue_contextual_title(&context.view(), &capture, 0, &output));
        let epoch = state.peon.label_epochs.read().unwrap()[id];
        apply_output_label_update(&context.view(), ("Running tests".into(), epoch));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.label,
            "My auth task"
        );
    }

    fn test_output_capture(runtime_identity: &RuntimeIdentity) -> PeonOutputCaptureIdentity {
        PeonOutputCaptureIdentity {
            input_generation: 0,
            min_revision: 0,
            first_revision: 1,
            last_revision: 2,
            runtime_instance_id: runtime_identity.runtime_instance_id.clone(),
            run_generation: runtime_identity.run_generation,
        }
    }

    fn output_session_fixture(path: &std::path::Path, session_id: &str) -> Arc<AppState> {
        let state = test_app_state_with_workspace(path);
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Old topic",
                    path.display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&crate::test_support::test_session_metadata(
                session_id,
                "Old topic",
                path.display().to_string(),
                "running",
                "now",
                "now",
            ));
        state
    }

    #[tokio::test]
    async fn resource_controls_queue_and_cancel_observations() {
        let _guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let id = "queued-observation";
        let state = output_session_fixture(dir.path(), id);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .output_buffer
            .push("ready".into());
        state.peon.last_output.write().unwrap().insert(
            id.into(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(600),
        );
        let slots = observation_slots();
        let busy = slots.clone().try_acquire_many_owned(2).unwrap();
        assert!(slots.clone().try_acquire_owned().is_err());
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tasks = tokio::task::JoinSet::new();
        let mut attempts = prepare_peon_attempts(&state, &mut HashMap::new(), &cancelled, || {});
        assert_eq!(attempts.len(), 1);
        spawn_prepared_peon_attempt(
            &mut tasks,
            slots.clone(),
            attempts.pop().unwrap(),
            |_, _| {},
        );
        tokio::task::yield_now().await;
        assert!(state.peon.in_flight.read().unwrap().contains(id));
        assert!(
            state.peon.diagnostics.read().unwrap()[id]
                .snapshot
                .last_attempt_at
                .is_none(),
            "waiting for capacity must not start the health deadline"
        );
        slots.close();
        shutdown_inference_tasks(&mut tasks, &cancelled).await;
        assert!(tasks.is_empty());
        assert!(!state.peon.in_flight.read().unwrap().contains(id));
        assert!(!diagnostic_leases().lock().unwrap().contains_key(id));
        drop(busy);
    }

    fn output_attempt_fixture(
        path: &std::path::Path,
        session_id: &str,
    ) -> (Arc<AppState>, AttemptContext) {
        let state = output_session_fixture(path, session_id);
        let runtime_identity = state.sessions.lock().unwrap()[session_id]
            .runtime
            .identity();
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.into());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity)
            .expect("output attempt should start");
        let context = attempt_context(state.clone(), session_id, &attempt);
        (state, context)
    }

    #[test]
    fn peon_summary_requires_output_captured_after_committed_input() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let session_id = "peon-summary-input-fence";
        let (state, context) = output_attempt_fixture(dir.path(), session_id);
        let runtime_identity = context.attempt().runtime_identity.clone();
        let capture = test_output_capture(&runtime_identity);
        let view = context.view();
        {
            let sessions = state.sessions.lock().unwrap();
            let handle = &sessions[session_id];
            assert!(capture.is_current_for(&handle.runtime));
        }

        crate::runtime::observed_status::mark_committed_input_working(
            &state,
            session_id,
            crate::runtime::observed_status::CommittedInput {
                output_boundary: Some(capture.last_revision),
                line_completed: true,
                printable_keystroke: false,
                mouse_button_event: false,
            },
        );
        let fresh_capture = {
            let sessions = state.sessions.lock().unwrap();
            let handle = &sessions[session_id];
            assert!(view.is_current_with_session(handle));
            assert_eq!(handle.runtime.committed_input_sequence, 1);
            assert!(!capture.is_current_for(&handle.runtime));
            PeonOutputCaptureIdentity {
                input_generation: handle.runtime.next_prompt.input_revision(),
                min_revision: handle.runtime.min_peon_output_revision,
                first_revision: 3,
                last_revision: 4,
                ..capture.clone()
            }
        };

        let application = crate::session_application::SessionApplication::new(state.clone());
        let inference = peon::parse_inference(r#"{"status":"working","confidence":0.85}"#);
        let stored_summary = || {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap()
                .summary
        };
        let stale = application.persist_peon_observation(
            &view,
            &capture,
            inference.as_ref(),
            None,
            Some("Pre-input output"),
            "2026-11-30T10:00:00Z",
        );
        assert!(stale.is_none());
        assert_eq!(stored_summary(), None);
        assert!(state.sessions.lock().unwrap()[session_id]
            .info
            .summary
            .is_none());
        assert!(application.get_summary_log(session_id).unwrap().is_empty());

        drop(context);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.into());
        let fresh_attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity)
            .expect("fresh output attempt should start");
        let fresh_context = attempt_context(state.clone(), session_id, &fresh_attempt);
        let fresh = application
            .persist_peon_observation(
                &fresh_context.view(),
                &fresh_capture,
                inference.as_ref(),
                None,
                Some("Post-input output"),
                "2026-11-30T10:00:01Z",
            )
            .expect("fresh output should be admitted");
        assert!(fresh.inference_persisted);
        assert_eq!(stored_summary().as_deref(), Some("Post-input output"));
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .summary
                .as_deref(),
            Some("Post-input output")
        );
        let history = application.get_summary_log(session_id).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].summary, "Post-input output");
    }

    #[tokio::test]
    async fn next_prompt_keeps_completion_output_that_arrived_during_inference() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        for persist in [true, false] {
            check_output_arriving_during_inference(dir.path(), persist).await;
        }
    }

    async fn check_output_arriving_during_inference(path: &std::path::Path, persist: bool) {
        let id = "finishing";
        let mut state = output_session_fixture(path, id);
        if !persist {
            *state.workspace.lock().unwrap() = None;
        }
        configure_working_provider(&mut state);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime.peon_output_revision =
                handle.output_buffer.push("Testing the change".into());
        }
        let now = tokio::time::Instant::now();
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(id.into(), now - std::time::Duration::from_secs(5));
        let arrived = now - std::time::Duration::from_secs(2);
        run_single_peon_pass_for_tests(state.clone(), move |state, id| {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime.peon_output_revision = handle
                .output_buffer
                .push("Test failed. Fix refresh.".into());
            state
                .peon
                .last_output
                .write()
                .unwrap()
                .insert(id.into(), arrived);
        })
        .await;
        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[id];
        assert_eq!(handle.runtime.peon_output_revision, 2);
        let scheduled = state.peon.last_output.read().unwrap()[id];
        if persist {
            assert_eq!(handle.runtime.min_peon_output_revision, 1);
            assert_eq!(scheduled, arrived);
        } else {
            assert!(
                scheduled >= now,
                "transient hold must restart the retry delay"
            );
        }
    }

    fn configure_working_provider(state: &mut Arc<AppState>) {
        let mutable = Arc::get_mut(state).unwrap();
        mutable.peon.config.interval_secs = 1;
        mutable.providers = providers::ProviderManager::for_tests(
            providers::ProviderSettingsPayload {
                providers: vec![providers::ProviderSettingsEntry {
                    id: "ollama".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: providers::ProviderCapacityState::Healthy,
                    override_state: None,
                }],
                ..Default::default()
            },
            vec![providers::FakeProvider::new("ollama")
                .stdout(r#"{"observedStatus":"working","summary":"Old output","confidence":0.9}"#)],
        );
        mutable
            .providers
            .mark_applied_for_tests("ollama", Some("test-model"));
    }

    #[tokio::test]
    async fn superseded_output_leaves_peon_scheduling_intact() {
        let _lease_guard = diagnostic_test_guard();
        assert_superseded_output_preserves_scheduling(true).await;
        assert_superseded_output_preserves_scheduling(false).await;
    }

    async fn assert_superseded_output_preserves_scheduling(workspace_open: bool) {
        use crate::runtime::observed_status::{mark_committed_input_working, CommittedInput};
        use std::time::Duration;
        use tokio::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let id = "superseded-output-scheduling";
        let mut state = output_session_fixture(dir.path(), id);
        if !workspace_open {
            *state.workspace.lock().unwrap() = None;
        }
        configure_working_provider(&mut state);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .output_buffer
            .push("Finished the previous task".into());
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(id.into(), Instant::now() - Duration::from_secs(2));
        state
            .peon
            .last_inference
            .write()
            .unwrap()
            .insert(id.into(), "previous inference".into());

        let new_output_at = Instant::now() + Duration::from_secs(60);
        let staged = Arc::new(AtomicBool::new(false));
        let staged_input = staged.clone();
        let (shutdown, shutdown_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(peon_loop_until(
            state.clone(),
            async {
                let _ = shutdown_rx.await;
            },
            move |state, session_id| {
                let revision = state.sessions.lock().unwrap()[session_id]
                    .output_buffer
                    .revision();
                mark_committed_input_working(
                    state,
                    session_id,
                    CommittedInput {
                        output_boundary: Some(revision),
                        line_completed: true,
                        printable_keystroke: false,
                        mouse_button_event: false,
                    },
                );
                state
                    .peon
                    .last_output
                    .write()
                    .unwrap()
                    .insert(session_id.into(), new_output_at);
                staged_input.store(true, Ordering::SeqCst);
            },
        ));
        let finished = tokio::time::timeout(Duration::from_secs(5), async {
            while !staged.load(Ordering::SeqCst)
                || state.peon.in_flight.read().unwrap().contains(id)
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        stop_test_peon_loop(task, shutdown).await;
        finished.expect("the captured result should reach the write boundary and finish");

        assert_eq!(
            state.peon.last_inference.read().unwrap()[id],
            "previous inference"
        );
        assert_eq!(state.peon.last_output.read().unwrap()[id], new_output_at);
    }

    #[test]
    fn output_label_update_cannot_restore_a_topic_after_reset() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let session_id = "output-label-reset";
        let (state, context) = output_attempt_fixture(dir.path(), session_id);
        let inference = peon::parse_inference(r#"{"status":"working","confidence":0.85}"#);
        let persistence = crate::session_application::SessionApplication::new(state.clone())
            .persist_peon_observation(
                &context.view(),
                &test_output_capture(&context.attempt().runtime_identity),
                inference.as_ref(),
                None,
                Some("Old inferred topic"),
                "later",
            )
            .expect("current output should be admitted");
        let label_update = persistence
            .label_update
            .expect("output inference should return a label update");

        crate::session_application::SessionApplication::new(state.clone())
            .reset_session_topic(session_id, None);
        apply_output_label_update(&context.view(), label_update);

        let placeholder = crate::session_types::placeholder_label(session_id);
        assert_eq!(
            state.sessions.lock().unwrap()[session_id].info.label,
            placeholder
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap()
                .label,
            placeholder
        );
    }

    #[test]
    fn late_initial_prompt_label_cannot_restore_after_terminal_input() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "initial-prompt-label-race";
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let runtime_identity = runtime.identity();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "shared startup context",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        let mut metadata = crate::test_support::test_session_metadata(
            session_id,
            "shared startup context",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.label_from_initial_prompt = true;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(session_id.to_string(), 0);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity)
            .expect("initial prompt attempt should start");
        let context = attempt_context(state.clone(), session_id, &attempt);

        assert!(
            crate::session_application::SessionApplication::new(state.clone())
                .record_user_input_topic(session_id, "fix the child-specific task", true, None)
        );
        assert!(
            !crate::session_application::SessionApplication::new(state.clone())
                .persist_input_label(&context.view(), "late startup topic".into(), 0, true, false)
        );
        assert_eq!(
            state.sessions.lock().unwrap()[session_id].info.label,
            "fix the child-specific task"
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap()
                .label,
            "fix the child-specific task"
        );

        let switched_workspace = tempfile::tempdir().unwrap();
        crate::test_support::swap_workspace(state.as_ref(), switched_workspace.path());
        assert!(
            !crate::session_application::SessionApplication::new(state.clone())
                .persist_input_label(
                    &context.view(),
                    "late startup topic after workspace switch".into(),
                    0,
                    true,
                    false,
                )
        );
        assert_eq!(
            state.sessions.lock().unwrap()[session_id].info.label,
            "fix the child-specific task"
        );

        *state.workspace.lock().unwrap() = None;
        assert!(
            !crate::session_application::SessionApplication::new(state.clone())
                .persist_input_label(
                    &context.view(),
                    "late startup topic without workspace".into(),
                    0,
                    true,
                    false,
                )
        );
        assert_eq!(
            state.sessions.lock().unwrap()[session_id].info.label,
            "fix the child-specific task"
        );
    }

    fn test_runtime_identity(name: &str, generation: u64) -> RuntimeIdentity {
        RuntimeIdentity {
            runtime_instance_id: name.to_string(),
            run_generation: generation,
        }
    }

    fn attempt_context(
        state: Arc<AppState>,
        session_id: &str,
        attempt: &PeonDiagnosticAttempt,
    ) -> AttemptContext {
        AttemptContext::new(
            state,
            session_id.to_string(),
            attempt.clone(),
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn spawn_test_peon_loop(
        state: Arc<AppState>,
    ) -> (
        tokio::task::JoinHandle<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (shutdown, receiver) = tokio::sync::oneshot::channel();
        (tokio::spawn(peon_loop_for_test(state, receiver)), shutdown)
    }

    async fn stop_test_peon_loop(
        task: tokio::task::JoinHandle<()>,
        shutdown: tokio::sync::oneshot::Sender<()>,
    ) {
        let _ = shutdown.send(());
        task.await.expect("test Peon loop should shut down cleanly");
    }

    #[tokio::test]
    async fn graceful_shutdown_bounds_inference_task_drain() {
        let mut inference_tasks = tokio::task::JoinSet::new();
        inference_tasks.spawn(std::future::pending::<()>());
        let cancellation = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let started = tokio::time::Instant::now();
        shutdown_inference_tasks(&mut inference_tasks, &cancellation).await;

        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "graceful shutdown must not wait indefinitely for inference tasks"
        );
        assert!(inference_tasks.join_next().await.is_some());
        assert!(cancellation.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn shutdown_cancels_post_processing_before_detached_work_can_start() {
        let mut inference_tasks = tokio::task::JoinSet::new();
        let cancellation = Arc::new(std::sync::atomic::AtomicBool::new(false));

        shutdown_inference_tasks(&mut inference_tasks, &cancellation).await;

        assert!(cancellation.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn shutdown_of_started_blocking_inference_releases_diagnostic_attempt_state() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let mut state = crate::test_support::test_app_state_with_workspace(dir.path());
        let provider_entered = Arc::new(Barrier::new(2));
        let provider_release = Arc::new(Barrier::new(2));
        let settings = providers::ProviderSettingsPayload {
            providers: vec![providers::ProviderSettingsEntry {
                id: "ollama".into(),
                enabled: true,
                fallback_order: 0,
                model: None,
                default_state: providers::ProviderCapacityState::Healthy,
                override_state: None,
            }],
            ..Default::default()
        };
        let fake_provider = providers::FakeProvider::new("ollama")
            .stdout(r#"{"status":"working","confidence":0.9}"#)
            .with_barriers(provider_entered.clone(), provider_release.clone());
        let state_mut = Arc::get_mut(&mut state).unwrap();
        state_mut.providers = providers::ProviderManager::for_tests(settings, vec![fake_provider]);
        state_mut
            .providers
            .mark_applied_for_tests("ollama", Some("test-model"));
        state_mut.peon.config.interval_secs = 0;

        let session_id = "shutdown-blocking-inference";
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        state.sessions.lock().unwrap().insert(
            session_id.into(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Blocking inference",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx: tokio::sync::watch::channel(false).0,
                output_buffer: {
                    let mut output = peon::RingBuffer::new(200);
                    output.push("provider input".into());
                    output
                },
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state.peon.last_output.write().unwrap().insert(
            session_id.into(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(1),
        );

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let loop_task = tokio::spawn(peon_loop_for_test(state.clone(), shutdown_rx));
        tokio::task::spawn_blocking(move || provider_entered.wait())
            .await
            .unwrap();

        shutdown_tx.send(()).unwrap();
        // The provider call is deliberately blocking. Release it after
        // shutdown starts so the runtime can finish its bounded drain instead
        // of waiting forever for a barrier that this test releases too late.
        tokio::task::spawn_blocking(move || provider_release.wait())
            .await
            .unwrap();
        loop_task.await.unwrap();

        assert!(!state.peon.in_flight.read().unwrap().contains(session_id));
        assert!(!diagnostic_leases().lock().unwrap().contains_key(session_id));
        assert!(!state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key(session_id));
    }

    #[test]
    fn stale_attempt_cleanup_cannot_release_a_newer_session_lease() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "generation-guard";

        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let runtime_identity = test_runtime_identity(session_id, 1);
        let first_attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity.clone())
            .expect("first attempt should start");
        state.peon.timeout_attempt(session_id, &first_attempt);

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let second_attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity)
            .expect("second attempt should start");
        assert!(second_attempt.generation > first_attempt.generation);

        state.peon.finish_attempt(session_id, &first_attempt);
        assert_eq!(
            diagnostic_leases().lock().unwrap().get(session_id),
            Some(&(
                second_attempt.generation,
                second_attempt.runtime_identity.clone()
            ))
        );
        assert!(state.peon.in_flight.read().unwrap().contains(session_id));
        assert_eq!(
            state
                .peon
                .diagnostics
                .read()
                .unwrap()
                .get(session_id)
                .unwrap()
                .snapshot
                .attempt_count,
            Some(2)
        );

        state.peon.finish_attempt(session_id, &second_attempt);
        assert!(!state.peon.in_flight.read().unwrap().contains(session_id));
    }

    #[test]
    fn peon_output_capture_identity_rejects_stale_input_and_runtime_generations() {
        let identity = PeonOutputCaptureIdentity {
            input_generation: 3,
            min_revision: 12,
            first_revision: 15,
            last_revision: 21,
            runtime_instance_id: "runtime-a".to_string(),
            run_generation: 7,
        };
        let runtime = RuntimeIdentity {
            runtime_instance_id: "runtime-a".to_string(),
            run_generation: 7,
        };

        assert!(identity.is_current(3, 12, &runtime));
        assert!(!identity.is_current(4, 12, &runtime));
        assert!(!identity.is_current(3, 13, &runtime));
        assert!(!identity.is_current(
            3,
            12,
            &RuntimeIdentity {
                runtime_instance_id: "runtime-b".to_string(),
                run_generation: 7,
            }
        ));
        assert!(!identity.is_current(
            3,
            12,
            &RuntimeIdentity {
                runtime_instance_id: "runtime-a".to_string(),
                run_generation: 8,
            }
        ));
    }

    #[test]
    fn attempt_context_currentness_includes_cancellation() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "attempt-context-cancellation";
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let runtime_identity = runtime.identity();
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Attempt context cancellation",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx: tokio::sync::watch::channel(false).0,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity)
            .expect("diagnostic attempt should start");
        let cancellation = Arc::new(AtomicBool::new(false));
        let context =
            AttemptContext::new(state, session_id.to_string(), attempt, cancellation.clone());
        assert!(context.is_current());

        cancellation.store(true, Ordering::SeqCst);

        assert!(!context.is_current());
    }

    #[test]
    fn cancelled_attempt_context_blocks_all_peon_persistence() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "cancelled-attempt-persistence";
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let runtime_identity = runtime.identity();
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Original topic",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx: tokio::sync::watch::channel(false).0,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        let mut metadata = test_session_metadata(
            session_id,
            "Original topic",
            &dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.terminal_outcome = None;
        metadata.pending_terminal_status = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let attempt = state
            .peon
            .begin_attempt(session_id, runtime_identity.clone())
            .expect("diagnostic attempt should start");
        let cancellation = Arc::new(AtomicBool::new(false));
        let context = AttemptContext::new(
            state.clone(),
            session_id.to_string(),
            attempt,
            cancellation.clone(),
        );
        let context_view = context.view();
        assert!(context_view.is_current());

        cancellation.store(true, Ordering::SeqCst);

        let application = crate::session_application::SessionApplication::new(state.clone());
        assert!(!application.persist_input_label(
            &context_view,
            "Cancelled topic".into(),
            0,
            false,
            false,
        ));
        assert_eq!(
            state.sessions.lock().unwrap()[session_id].info.label,
            "Original topic"
        );
        metadata = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(metadata.label, "Original topic");

        let inference = peon::parse_inference(r#"{"status":"blocked","confidence":0.9}"#);
        let persisted = application.persist_peon_observation(
            &context_view,
            &test_output_capture(&runtime_identity),
            inference.as_ref(),
            None,
            Some("cancelled attempt summary"),
            "later",
        );
        assert!(persisted.is_none());
        metadata = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(metadata.label, "Original topic");
        assert_eq!(metadata.observed_status, None);
        assert_eq!(metadata.summary, None);

        let output_range = crate::session_application::PeonObservationOutputRange {
            runtime_instance_id: runtime_identity.runtime_instance_id,
            run_generation: runtime_identity.run_generation,
            first_revision: 1,
            last_revision: 1,
        };
        let workflow_observation = peon::PeonWorkflowObservation {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "Cancelled workflow observation".into(),
            evidence: "captured output".into(),
            problem_area: None,
            reported_impact: crate::workflow_observations::Impact::Low,
            confidence: 0.8,
        };
        let recorded = application.record_peon_workflow_observations(
            Some(dir.path()),
            &context_view,
            &output_range,
            &["captured output".to_string()],
            &[workflow_observation],
        );
        assert!(!recorded.accepted_observation);
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .workspace_observations()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn attempt_context_drop_releases_its_lease_and_preserves_terminal_diagnostics() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "attempt-context-drop";
        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity("context-drop", 1))
            .expect("diagnostic attempt should start");
        state.peon.timeout_attempt(session_id, &attempt);
        let context = AttemptContext::new(
            state.clone(),
            session_id.to_string(),
            attempt.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );

        drop(context);

        assert!(!diagnostic_leases().lock().unwrap().contains_key(session_id));
        assert!(!state.peon.in_flight.read().unwrap().contains(session_id));
        assert_eq!(
            state.peon.diagnostics.read().unwrap()[session_id]
                .snapshot
                .scheduler_state,
            crate::session_types::PeonSchedulerState::Failed
        );
    }

    #[test]
    fn stale_attempt_context_drop_cannot_release_a_newer_session_lease() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "attempt-context-stale-drop";
        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let first_attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity("context-stale", 1))
            .expect("first attempt should start");
        let first_context = AttemptContext::new(
            state.clone(),
            session_id.to_string(),
            first_attempt.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        state.peon.timeout_attempt(session_id, &first_attempt);

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let second_attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity("context-stale", 1))
            .expect("second attempt should start");

        drop(first_context);

        assert_eq!(
            diagnostic_leases().lock().unwrap().get(session_id),
            Some(&(
                second_attempt.generation,
                second_attempt.runtime_identity.clone()
            ))
        );
        assert!(state.peon.in_flight.read().unwrap().contains(session_id));
        assert_eq!(
            state.peon.diagnostics.read().unwrap()[session_id].attempt_generation,
            second_attempt.generation
        );
    }

    #[test]
    fn timed_out_runtime_completion_is_rejected_after_runtime_replacement() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "runtime-replacement-diagnostic";
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let old_runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let old_identity = old_runtime.identity();
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id.to_string(),
                    "Runtime replacement",
                    &dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: old_runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let old_attempt = state
            .peon
            .begin_attempt(session_id, old_identity.clone())
            .expect("old runtime attempt should start");
        state.peon.timeout_attempt(session_id, &old_attempt);

        crate::session_application::SessionApplication::new(state.clone())
            .clear_ended_session_tracking(session_id);
        assert!(!state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key(session_id));

        let new_runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let new_identity = new_runtime.identity();
        assert_ne!(old_identity, new_identity);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = new_runtime;
        state.peon.mark_candidate(session_id);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        let new_attempt = state
            .peon
            .begin_attempt(session_id, new_identity)
            .expect("replacement runtime attempt should start");
        crate::session_application::SessionApplication::new(state.clone())
            .clear_ended_session_tracking_for_runtime(session_id, &old_identity);
        assert_eq!(
            diagnostic_leases().lock().unwrap().get(session_id),
            Some(&(new_attempt.generation, new_attempt.runtime_identity.clone()))
        );

        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"blocked","confidence":0.9}"#),
            observation: None,
            attempts: Vec::new(),
            runtime: HashMap::new(),
        };
        let old_context = attempt_context(state.clone(), session_id, &old_attempt);
        assert!(!old_context.is_current());
        assert!(!state
            .peon
            .complete_attempt(session_id, &old_attempt, &result));
        state.peon.finish_attempt(session_id, &old_attempt);
        assert_eq!(
            diagnostic_leases().lock().unwrap().get(session_id),
            Some(&(new_attempt.generation, new_attempt.runtime_identity.clone()))
        );
        assert!(state.peon.in_flight.read().unwrap().contains(session_id));
        assert_eq!(
            state.peon.diagnostics.read().unwrap()[session_id]
                .snapshot
                .scheduler_state,
            crate::session_types::PeonSchedulerState::InFlight
        );
        let application = crate::session_application::SessionApplication::new(state.clone());
        assert!(application
            .persist_peon_observation(
                &old_context.view(),
                &test_output_capture(&new_attempt.runtime_identity),
                result.inference.as_ref(),
                None,
                None,
                "later",
            )
            .is_none());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&test_session_metadata(
                session_id,
                "Runtime replacement",
                &dir.path().display().to_string(),
                "running",
                "now",
                "now",
            ));
        let observation_result = application.record_peon_workflow_observations(
            Some(dir.path()),
            &old_context.view(),
            &crate::session_application::PeonObservationOutputRange {
                runtime_instance_id: old_attempt.runtime_identity.runtime_instance_id.clone(),
                run_generation: old_attempt.runtime_identity.run_generation,
                first_revision: 1,
                last_revision: 1,
            },
            &["old runtime evidence".to_string()],
            &[peon::PeonWorkflowObservation {
                kind: crate::workflow_observations::ObservationKind::Obstacle,
                description: "old runtime observation".into(),
                evidence: "old runtime evidence".into(),
                problem_area: None,
                reported_impact: crate::workflow_observations::Impact::Low,
                confidence: 0.8,
            }],
        );
        assert!(!observation_result.accepted_observation);
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .workspace_observations()
            .unwrap()
            .is_empty());
        assert_eq!(new_attempt.generation, 1);
    }

    #[test]
    fn completed_diagnostic_cleanup_uses_retained_runtime_identity_after_lease_release() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "completed-diagnostic-cleanup";
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let identity = runtime.identity();
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Completed diagnostic",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.into());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, identity.clone())
            .expect("diagnostic attempt should start");
        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"working","confidence":0.85}"#),
            observation: None,
            attempts: Vec::new(),
            runtime: HashMap::new(),
        };
        assert!(state.peon.complete_attempt(session_id, &attempt, &result));
        state.peon.finish_attempt(session_id, &attempt);
        assert!(!diagnostic_leases().lock().unwrap().contains_key(session_id));
        assert!(state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key(session_id));

        crate::session_application::SessionApplication::new(state.clone())
            .clear_ended_session_tracking_for_runtime(session_id, &identity);

        assert!(!state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key(session_id));
    }

    #[test]
    fn stale_runtime_cleanup_does_not_clear_a_replacement_completed_diagnostic() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "replacement-completed-diagnostic";
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let old_runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let old_identity = old_runtime.identity();
        state.sessions.lock().unwrap().insert(
            session_id.to_string(),
            crate::SessionHandle {
                info: test_session_info(
                    session_id,
                    "Replacement diagnostic",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: old_runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.into());
        state.peon.mark_candidate(session_id);
        let old_attempt = state
            .peon
            .begin_attempt(session_id, old_identity.clone())
            .expect("old attempt should start");
        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"working","confidence":0.85}"#),
            observation: None,
            attempts: Vec::new(),
            runtime: HashMap::new(),
        };
        assert!(state
            .peon
            .complete_attempt(session_id, &old_attempt, &result));
        state.peon.finish_attempt(session_id, &old_attempt);

        let new_runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let new_identity = new_runtime.identity();
        assert_ne!(old_identity, new_identity);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = new_runtime;
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.into());
        state.peon.mark_candidate(session_id);
        let new_attempt = state
            .peon
            .begin_attempt(session_id, new_identity)
            .expect("replacement attempt should start");
        assert!(state
            .peon
            .complete_attempt(session_id, &new_attempt, &result));
        state.peon.finish_attempt(session_id, &new_attempt);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(session_id.into(), tokio::time::Instant::now());

        crate::session_application::SessionApplication::new(state.clone())
            .clear_ended_session_tracking_for_runtime(session_id, &old_identity);

        assert!(state
            .peon
            .diagnostics
            .read()
            .unwrap()
            .contains_key(session_id));
        assert!(state
            .peon
            .last_output
            .read()
            .unwrap()
            .contains_key(session_id));
    }

    #[test]
    fn diagnostic_eviction_preserves_all_in_flight_entries_and_leases() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());

        for index in 0..crate::MAX_PEON_DIAGNOSTIC_SESSIONS {
            let session_id = format!("in-flight-{index}");
            state
                .peon
                .in_flight
                .write()
                .unwrap()
                .insert(session_id.clone());
            state.peon.mark_candidate(&session_id);
            let attempt = state
                .peon
                .begin_attempt(
                    &session_id,
                    test_runtime_identity(&session_id, index as u64 + 1),
                )
                .expect("in-flight diagnostic should start");
            if index == 0 {
                state.peon.timeout_attempt(&session_id, &attempt);
            }
        }

        state.peon.mark_candidate("new-diagnostic");

        {
            let leases = diagnostic_leases().lock().unwrap();
            let diagnostics = state.peon.diagnostics.read().unwrap();
            let in_flight = state.peon.in_flight.read().unwrap();
            assert_eq!(diagnostics.len(), crate::MAX_PEON_DIAGNOSTIC_SESSIONS);
            assert!(!diagnostics.contains_key("new-diagnostic"));
            for index in 0..crate::MAX_PEON_DIAGNOSTIC_SESSIONS {
                let session_id = format!("in-flight-{index}");
                assert!(diagnostics.contains_key(&session_id));
                assert_eq!(leases.get(&session_id).map(|lease| lease.0), Some(1));
                if index == 0 {
                    assert!(!in_flight.contains(&session_id));
                } else {
                    assert!(in_flight.contains(&session_id));
                }
            }
        }
    }

    #[test]
    fn provider_exhaustion_keeps_lease_until_post_processing_finishes() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "provider-exhaustion-lease";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("provider exhaustion attempt should start");

        state.peon.fail_attempt(
            session_id,
            &attempt,
            "provider_exhausted",
            "all providers failed",
            Some("ollama"),
            Some("gemma4:latest"),
        );

        assert!(state.peon.in_flight.read().unwrap().contains(session_id));
        assert_eq!(
            diagnostic_leases().lock().unwrap().get(session_id),
            Some(&(attempt.generation, attempt.runtime_identity.clone()))
        );
        assert_eq!(
            state.peon.diagnostics.read().unwrap()[session_id]
                .snapshot
                .scheduler_state,
            crate::session_types::PeonSchedulerState::Failed
        );
        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(snapshot.provider_id.as_deref(), Some("ollama"));
        assert_eq!(snapshot.provider_model.as_deref(), Some("gemma4:latest"));

        state.peon.finish_attempt(session_id, &attempt);
        assert!(!state.peon.in_flight.read().unwrap().contains(session_id));
    }

    #[test]
    fn diagnostic_provider_and_error_strings_are_bounded() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "bounded-diagnostics";
        let oversized = "x".repeat(MAX_DIAGNOSTIC_TEXT_CHARS + 20);

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"working","confidence":0.85}"#),
            observation: Some(providers::ProviderObservation {
                provider_id: oversized.clone(),
                provider_label: "provider".into(),
                provider_model: Some(oversized.clone()),
                provider_state: "healthy".into(),
            }),
            attempts: vec![providers::AttemptRecord {
                provider_id: oversized.clone(),
                outcome: providers::AttemptOutcome::Succeeded,
            }],
            runtime: HashMap::new(),
        };

        assert!(state.peon.complete_attempt(session_id, &attempt, &result));
        {
            let diagnostics = state.peon.diagnostics.read().unwrap();
            let diagnostic = &diagnostics[session_id].snapshot;
            assert!(
                diagnostic.provider_id.as_ref().unwrap().chars().count()
                    <= MAX_DIAGNOSTIC_TEXT_CHARS
            );
            assert!(
                diagnostic.provider_model.as_ref().unwrap().chars().count()
                    <= MAX_DIAGNOSTIC_TEXT_CHARS
            );
        }

        state.peon.finish_attempt(session_id, &attempt);
        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let next_attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("second diagnostic attempt should start");
        state.peon.fail_attempt(
            session_id,
            &next_attempt,
            "provider_exhausted",
            &oversized,
            None,
            None,
        );
        let error_summary = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .error_summary
            .clone()
            .unwrap();
        assert!(error_summary.chars().count() <= MAX_DIAGNOSTIC_TEXT_CHARS);
        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(snapshot.provider_id, None);
        assert_eq!(snapshot.provider_model, None);
        state.peon.finish_attempt(session_id, &next_attempt);
    }

    #[test]
    fn timeout_attempt_preserves_provider_context() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "timeout-provider-context";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        let provider_failure = ProviderFailureContext {
            provider_id: Some("opencode".into()),
            provider_model: Some("sonnet".into()),
        };

        state
            .peon
            .timeout_attempt_with_context(session_id, &attempt, Some(&provider_failure));

        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(snapshot.provider_id.as_deref(), Some("opencode"));
        assert_eq!(snapshot.provider_model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn completed_attempt_records_a_terminal_outcome_reason() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "completed-reason";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"working","confidence":0.85}"#),
            observation: None,
            attempts: vec![],
            runtime: HashMap::new(),
        };

        assert!(state.peon.complete_attempt(session_id, &attempt, &result));

        let reason = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .reason
            .clone();
        assert_eq!(reason.as_deref(), Some("inference_succeeded"));
    }

    #[test]
    fn mark_idle_after_failure_clears_the_stale_failure_context() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "idle-after-failure";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        state.peon.fail_attempt(
            session_id,
            &attempt,
            "provider_exhausted",
            "all providers failed",
            Some("ollama"),
            Some("gemma4:latest"),
        );
        state.peon.finish_attempt(session_id, &attempt);

        state.peon.mark_idle(session_id, "no_new_silent_output");

        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(
            snapshot.scheduler_state,
            crate::session_types::PeonSchedulerState::Idle
        );
        assert_eq!(snapshot.reason.as_deref(), Some("no_new_silent_output"));
        assert_eq!(snapshot.error_summary, None);
        assert_eq!(snapshot.provider_id, None);
        assert_eq!(snapshot.provider_model, None);
    }

    #[test]
    fn mark_candidate_after_failure_clears_the_stale_failure_context() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "candidate-after-failure";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        state.peon.fail_attempt(
            session_id,
            &attempt,
            "provider_exhausted",
            "all providers failed",
            Some("ollama"),
            Some("gemma4:latest"),
        );
        state.peon.finish_attempt(session_id, &attempt);

        state.peon.mark_candidate(session_id);

        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(
            snapshot.scheduler_state,
            crate::session_types::PeonSchedulerState::Candidate
        );
        assert_eq!(snapshot.error_summary, None);
        assert_eq!(snapshot.provider_id, None);
        assert_eq!(snapshot.provider_model, None);
    }

    #[test]
    fn mark_idle_after_completion_preserves_the_last_successful_provider() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let session_id = "idle-after-completion";

        state
            .peon
            .in_flight
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state.peon.mark_candidate(session_id);
        let attempt = state
            .peon
            .begin_attempt(session_id, test_runtime_identity(session_id, 1))
            .expect("diagnostic attempt should start");
        let result = providers::ProviderRunResult {
            inference: peon::parse_inference(r#"{"status":"working","confidence":0.85}"#),
            observation: Some(providers::ProviderObservation {
                provider_id: "ollama".into(),
                provider_label: "provider".into(),
                provider_model: Some("gemma4:latest".into()),
                provider_state: "healthy".into(),
            }),
            attempts: vec![providers::AttemptRecord {
                provider_id: "ollama".into(),
                outcome: providers::AttemptOutcome::Succeeded,
            }],
            runtime: HashMap::new(),
        };
        assert!(state.peon.complete_attempt(session_id, &attempt, &result));
        state.peon.finish_attempt(session_id, &attempt);

        state.peon.mark_idle(session_id, "no_new_silent_output");

        let snapshot = state.peon.diagnostics.read().unwrap()[session_id]
            .snapshot
            .clone();
        assert_eq!(
            snapshot.scheduler_state,
            crate::session_types::PeonSchedulerState::Idle
        );
        assert_eq!(snapshot.provider_id.as_deref(), Some("ollama"));
        assert_eq!(snapshot.provider_model.as_deref(), Some("gemma4:latest"));
    }

    async fn run_until_input_label_complete(
        state: &Arc<AppState>,
        id: &str,
        call_counter: &AtomicUsize,
    ) {
        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        let completed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if call_counter.load(Ordering::SeqCst) > 0
                    && !state.peon.in_flight.read().unwrap().contains(id)
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        stop_test_peon_loop(task, shutdown).await;
        completed.expect("input label inference should complete");
        assert_eq!(call_counter.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn input_label_inference_only_updates_the_live_label() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let id = "label-only".to_string();
        let call_counter = Arc::new(AtomicUsize::new(0));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .with_counter(call_counter.clone())
                    .stdout(r#"{"status":"working","summary":"New label","confidence":0.85}"#)],
            ),
        });
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(
                    id.clone(),
                    "Old label",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state.peon.label_hint.write().unwrap().insert(
            id.clone(),
            crate::LabelHint {
                text: "describe this task".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.clone());

        run_until_input_label_complete(&state, &id, &call_counter).await;

        assert_eq!(state.sessions.lock().unwrap()[&id].info.label, "New label");
        assert!(!state.peon.in_flight.read().unwrap().contains(&id));
        assert!(!state.peon.last_inference.read().unwrap().contains_key(&id));
    }

    #[tokio::test]
    async fn input_label_request_survives_a_tick_where_the_session_is_already_in_flight() {
        let _lease_guard = diagnostic_test_guard();
        // Regression: peon_loop used to unconditionally drain label_pending
        // every tick; if the session already had an Output-mode inference
        // in_flight at that moment, the drained request was simply dropped
        // (never re-queued), so the one-shot InputLabel pass would silently
        // never run for that session.
        let dir = tempfile::tempdir().unwrap();
        let id = "label-survives-in-flight".to_string();
        let call_counter = Arc::new(AtomicUsize::new(0));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .with_counter(call_counter.clone())
                    .stdout(r#"{"status":"working","summary":"New label","confidence":0.85}"#)],
            ),
        });
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(
                    id.clone(),
                    "Old label",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        state.peon.label_hint.write().unwrap().insert(
            id.clone(),
            crate::LabelHint {
                text: "describe this task".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.clone());
        // Simulate an Output-mode inference already in flight for this
        // session at the moment the InputLabel request arrives.
        state.peon.in_flight.write().unwrap().insert(id.clone());

        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_single_peon_pass_for_tests(state.clone(), |_, _| {}),
        )
        .await
        .expect("blocked Peon pass should finish");
        assert_eq!(call_counter.load(Ordering::SeqCst), 0);

        assert_eq!(
            state.sessions.lock().unwrap()[&id].info.label,
            "Old label",
            "blocked by in_flight, so no inference should have run yet"
        );
        assert!(
            state.peon.label_pending.read().unwrap().contains(&id),
            "the request must be re-queued for a later tick, not dropped"
        );

        // The other inference finishes; the re-queued request should now go
        // through on a subsequent tick.
        state.peon.in_flight.write().unwrap().remove(&id);
        run_until_input_label_complete(&state, &id, &call_counter).await;

        assert_eq!(state.sessions.lock().unwrap()[&id].info.label, "New label");
    }

    #[tokio::test]
    async fn input_label_inference_preserves_committed_working_attention() {
        let _lease_guard = diagnostic_test_guard();
        // A restart/reload must not lose the Peon-authored topic (ADR 0029) —
        // the live SessionInfo update alone isn't durable.
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();
        let id = "label-persist".to_string();
        let call_counter = Arc::new(AtomicUsize::new(0));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
            evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                    orkworks.clone(),
                )
                .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .with_counter(call_counter.clone())
                    .stdout(
                        r#"{"status":"waiting_for_input","summary":"Persisted topic","confidence":0.85}"#,
                    )],
            ),
        });
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            id.clone(),
            "Session labelpe",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.observed_status = Some("working".into());
        info.attention = Some("working".into());
        info.metadata_source = Some("process".into());
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut meta = test_session_metadata(
                &id,
                "Session labelpe",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            meta.observed_status = Some("working".into());
            meta.attention = Some("working".into());
            meta.metadata_source = "process".into();
            ws.metadata.write_session(&meta);
        }
        state.peon.label_hint.write().unwrap().insert(
            id.clone(),
            crate::LabelHint {
                text: "describe this task".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.clone());

        run_until_input_label_complete(&state, &id, &call_counter).await;

        let info = state.sessions.lock().unwrap()[&id].info.clone();
        assert_eq!(info.label, "Persisted topic");
        assert_eq!(info.attention.as_deref(), Some("working"));
        let ws_guard = state.workspace.lock().unwrap();
        let meta = ws_guard
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        assert_eq!(meta.label, "Persisted topic");
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        assert_eq!(meta.attention.as_deref(), Some("working"));
    }

    #[tokio::test]
    async fn input_label_inference_rejects_a_blank_inferred_label() {
        let _lease_guard = diagnostic_test_guard();
        // Regression: an otherwise-valid inference with an empty/whitespace
        // summary must not durably blank out the synchronous fallback label
        // (the one-shot request would then be gone for good, per ADR 0029).
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();
        let id = "label-blank-rejected".to_string();
        let call_counter = Arc::new(AtomicUsize::new(0));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .with_counter(call_counter.clone())
                    .stdout(r#"{"status":"working","summary":"   ","confidence":0.85}"#)],
            ),
        });
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(
                    id.clone(),
                    "fallback from typed input",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&test_session_metadata(
                &id,
                "fallback from typed input",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            ));
        }
        state.peon.label_hint.write().unwrap().insert(
            id.clone(),
            crate::LabelHint {
                text: "describe this task".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.clone());

        run_until_input_label_complete(&state, &id, &call_counter).await;

        assert_eq!(
            state.sessions.lock().unwrap()[&id].info.label,
            "fallback from typed input"
        );
        let ws_guard = state.workspace.lock().unwrap();
        let meta = ws_guard
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        assert_eq!(meta.label, "fallback from typed input");
    }

    #[tokio::test]
    async fn input_label_inference_rejects_a_pr_number_dropping_label() {
        let _lease_guard = diagnostic_test_guard();
        // A provider summary that drops a PR number from the typed input is
        // not descriptive enough to replace the synchronous fallback label.
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();
        let id = "label-pr-number-rejected".to_string();
        // PR #249 is beyond the display fallback. A number-dropping model
        // response must therefore leave the bounded fallback untouched.
        let input_hint = format!("keep watching {}PR #249", "important changes ".repeat(6));
        let fallback_label: String = input_hint.chars().take(100).collect();
        let call_counter = Arc::new(AtomicUsize::new(0));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
            evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                    orkworks.clone(),
                )
                .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .stdout(
                        r#"{"status":"working","summary":"Monitoring pull request","confidence":0.85}"#,
                    )
                    .with_counter(call_counter.clone())],
            ),
        });
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(
                    id.clone(),
                    &fallback_label,
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&test_session_metadata(
                &id,
                &fallback_label,
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            ));
        }
        state.peon.label_hint.write().unwrap().insert(
            id.clone(),
            crate::LabelHint {
                text: input_hint,
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.clone());

        run_until_input_label_complete(&state, &id, &call_counter).await;

        assert_eq!(
            state.sessions.lock().unwrap()[&id].info.label,
            fallback_label
        );
        let ws_guard = state.workspace.lock().unwrap();
        let meta = ws_guard
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        assert_eq!(meta.label, fallback_label);
    }

    #[tokio::test]
    async fn shell_peon_inference_writes_metadata_and_diagnostics() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        // Create a mock harness script that echoes known JSON
        let harness_path = dir.path().join("mock-harness.sh");
        std::fs::write(&harness_path, "#!/bin/bash\necho '{\"status\":\"working\",\"summary\":\"test\",\"confidence\":0.85}'\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&harness_path, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .stdout(r#"{"status":"working","summary":"test","confidence":0.85}"#)],
            ),
        });

        // Create a session with some output in the ring buffer
        let session_id = "peon-test-1".to_string();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    harness: Some("generic-shell".into()),
                    harness_id: Some("generic-shell".into()),
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("$ cargo test".into());
            handle
                .output_buffer
                .push("test result: ok. 5 passed; 0 failed;".into());
            sessions.insert(session_id.clone(), handle);
        }

        // Write initial metadata
        {
            let ws = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "generic-shell".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        // Set last_output to trigger inference (5s ago = past debounce interval)
        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        // Run peon_loop in background
        let (task, shutdown) = spawn_test_peon_loop(state.clone());

        // Wait for metadata to be updated (poll up to 10 seconds)
        let mut inference_observed = false;
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let ws = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws {
                if let Some(meta) = ws.metadata.read_session("peon-test-1") {
                    if meta.metadata_source == "peon" {
                        // Verify metadata was updated correctly
                        assert_eq!(meta.status, "running");
                        assert_eq!(meta.observed_status, Some("working".into()));
                        assert_eq!(meta.summary, Some("Tests passed".into()));
                        assert_eq!(meta.peon_last_inference.is_some(), true);
                        assert_eq!(meta.metadata_source, "peon");
                        assert!((meta.metadata_confidence - 0.85).abs() < 0.001);
                        let diagnostics = state.peon.diagnostics.read().unwrap();
                        let diagnostic = diagnostics
                            .get("peon-test-1")
                            .expect("successful inference should have diagnostics");
                        assert_eq!(
                            diagnostic.snapshot.scheduler_state,
                            crate::session_types::PeonSchedulerState::Completed
                        );
                        assert!(diagnostic.snapshot.last_successful_inference_at.is_some());
                        assert_eq!(diagnostic.snapshot.provider_id.as_deref(), Some("opencode"));
                        assert_eq!(diagnostic.snapshot.attempt_count, Some(1));
                        inference_observed = true;
                        break;
                    }
                }
            }
        }

        assert!(
            inference_observed,
            "Peon did not update metadata within 10 seconds"
        );
        // Leave the polling scope so workspace and diagnostics guards are gone.
        stop_test_peon_loop(task, shutdown).await;
    }

    #[tokio::test]
    async fn peon_loop_does_not_start_duplicate_inference_while_in_flight() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let call_counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .stdout(r#"{"observedStatus":"working","confidence":0.85}"#)
                    .sleep_ms(3000)
                    .with_counter(call_counter.clone())],
            ),
        });

        let session_id = "peon-duplicate-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("quiet output".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        state.peon.last_output.write().unwrap().insert(
            session_id,
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2300)).await;
        stop_test_peon_loop(task, shutdown).await;

        let count = call_counter.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(count, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_does_not_repeat_inference_without_new_output() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let call_counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
            evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                    orkworks.clone(),
                )
                .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .stdout(r#"{"observedStatus":"working","summary":"still working","confidence":0.85}"#)
                    .with_counter(call_counter.clone())],
            ),
        });

        let session_id = "peon-no-repeat-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("unchanged output".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        state.peon.last_output.write().unwrap().insert(
            session_id,
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
        stop_test_peon_loop(task, shutdown).await;

        let count = call_counter.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(count, 1, "Peon should not re-infer without new output");
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_records_unapplied_provider() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 15,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::new(),
        });

        let session_id = "peon-failed-attempt-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("quiet output".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        stop_test_peon_loop(task, shutdown).await;

        assert!(
            state
                .peon
                .last_inference
                .read()
                .unwrap()
                .contains_key(&session_id),
            "failed Peon attempts should still be recorded in last_inference"
        );
        let diagnostics = state.peon.diagnostics.read().unwrap();
        let diagnostic = diagnostics
            .get(&session_id)
            .expect("failed inference should have diagnostics");
        assert_eq!(
            diagnostic.snapshot.scheduler_state,
            crate::session_types::PeonSchedulerState::Failed
        );
        assert_eq!(
            diagnostic.snapshot.reason.as_deref(),
            Some("provider_not_applied")
        );
        assert_eq!(
            diagnostic.snapshot.error_summary.as_deref(),
            Some("No Peon provider applied")
        );
        assert_eq!(diagnostic.snapshot.attempt_count, Some(1));
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_marks_idle_when_silent() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 1, // fast idle detection for test
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-idle-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("some past output".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        // Set last_output to 5 seconds ago (well past the 1s idle timeout)
        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        // Initialize session metadata so the idle timer can write observed_status.
        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        stop_test_peon_loop(task, shutdown).await;

        // Check metadata: observed_status should be "idle"
        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status.as_deref(), Some("idle"));
                assert_eq!(meta.metadata_source, "process");
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_marks_silent_working_session_idle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 1,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-working-idle-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut info = test_session_info(
                session_id.clone(),
                "Test",
                dir.path().display().to_string(),
                "running",
                "now",
            );
            info.lifecycle_phase = "active".into();
            info.metadata_source = Some("peon".into());
            info.metadata_confidence = Some(0.85);
            info.observed_status = Some("working".into());
            state.sessions.lock().unwrap().insert(
                session_id.clone(),
                crate::SessionHandle {
                    info,
                    kill_tx,
                    output_buffer: peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                        crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                        crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                    ),
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: crate::capacity_state::CapacityState::default(),
                    active_work_hook: false,
                },
            );
        }

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: metadata::MetadataProvenance {
                        attention_source: Some("process".into()),
                        attention_confidence: Some(1.0),
                        attention_origin: Some("process".into()),
                        ..Default::default()
                    },
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: Some("working".into()),
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: Some("Still working".into()),
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: Some("before".into()),
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "peon".into(),
                    metadata_confidence: 0.85,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );
        state
            .peon
            .last_inference
            .write()
            .unwrap()
            .insert(session_id.clone(), "before".into());

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status.as_deref(), Some("idle"));
                assert_eq!(meta.metadata_source, "peon");
                assert_eq!(meta.provenance.attention_source.as_deref(), Some("process"));
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions
                .get(&session_id)
                .unwrap()
                .info
                .observed_status
                .as_deref(),
            Some("idle")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_does_not_mark_recently_started_silent_session_idle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 5,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-recent-start-test".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "creating",
            "now",
        );
        info.lifecycle_phase = "creating".into();
        info.metadata_source = Some("process".into());
        info.metadata_confidence = Some(1.0);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "creating".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "creating".into(),
                    lifecycle: "creating".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        crate::runtime::terminal_runtime::set_session_status(&state, &session_id, "running").await;

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status, None);
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions.get(&session_id).unwrap().info.observed_status,
            None
        );
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_does_not_mark_running_session_without_last_output_idle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 5,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-missing-last-output-test".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "active".into();
        info.metadata_source = Some("process".into());
        info.metadata_confidence = Some(1.0);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status, None);
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions.get(&session_id).unwrap().info.observed_status,
            None
        );
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_eventually_marks_running_session_without_last_output_idle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 1,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-missing-last-output-eventual-idle-test".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "active".into();
        info.metadata_source = Some("process".into());
        info.metadata_confidence = Some(1.0);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status.as_deref(), Some("idle"));
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions
                .get(&session_id)
                .unwrap()
                .info
                .observed_status
                .as_deref(),
            Some("idle"),
        );
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_does_not_overwrite_existing_observed_status_with_idle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.path().join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 1,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::new(),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-idle-no-overwrite-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    observed_status: Some("blocked".into()),
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: Some("blocked".into()),
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert_eq!(meta.observed_status.as_deref(), Some("blocked"));
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn peon_loop_skips_sessions_in_ending_lifecycle() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode").stdout(
                    r#"{"status":"working","summary":"should-not-run","confidence":0.85}"#,
                )],
            ),
            bound_port: AtomicU16::new(0),
        });

        let session_id = "peon-ending-skip-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.info.lifecycle_phase = "ending".into();
            handle.output_buffer.push("finishing up".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        {
            let ws_guard = state.workspace.lock().unwrap();
            if let Some(ref ws) = *ws_guard {
                ws.metadata.write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Test".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "ending".into(),
                    lifecycle: "stopping".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: Some("ended".into()),
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
                    summary: None,
                    next_action: None,
                    needs_user_input: None,
                    detected_question: None,
                    suggested_options: None,
                    blocker_description: None,
                    failed_command: None,
                    failed_test: None,
                    capacity_hints: None,
                    peon_last_inference: None,
                    provider_id: None,
                    provider_label: None,
                    provider_model: None,
                    provider_state: None,
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: None,
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
            }
        }

        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(5),
        );

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        stop_test_peon_loop(task, shutdown).await;

        let ws_guard = state.workspace.lock().unwrap();
        if let Some(ref ws) = *ws_guard {
            if let Some(meta) = ws.metadata.read_session(&session_id) {
                assert!(meta.peon_last_inference.is_none());
            } else {
                panic!("session metadata not found");
            }
        } else {
            panic!("workspace not set up");
        }
    }

    struct SkippedWriteFixture {
        state: Arc<AppState>,
        calls: Arc<Mutex<Vec<(Vec<String>, String)>>>,
        session_id: String,
        output: &'static str,
        planted_at: tokio::time::Instant,
    }

    /// One running session and no workspace, so every Peon write is skipped while the
    /// fake provider keeps answering. `calls` records each provider prompt.
    fn skipped_write_fixture(dir: &std::path::Path) -> SkippedWriteFixture {
        let output = "some terminal output";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None), // no workspace → persist is always skipped
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: dir.join("missing-harness").display().to_string(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            // FakeProvider returns "idle" → reached_terminal=true inside spawn_blocking
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .with_invocations(calls.clone())
                    .stdout(r#"{"status":"idle","confidence":0.85}"#)],
            ),
        });

        let session_id = "peon-retry-persist-skipped-test".to_string();
        {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Test",
                        dir.display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push(output.into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), handle);
        }

        // Plant last_output 5s in the past — past the 1s interval, so session is
        // immediately eligible as a candidate.
        let before_test = tokio::time::Instant::now();
        state.peon.last_output.write().unwrap().insert(
            session_id.clone(),
            before_test - std::time::Duration::from_secs(5),
        );

        SkippedWriteFixture {
            state,
            calls,
            session_id,
            output,
            planted_at: before_test,
        }
    }

    /// Waits out the retry delay that the last pass restarted, then runs one more pass.
    async fn pass_after_retry_delay(state: &Arc<AppState>, session_id: &str) {
        let scheduled = state.peon.last_output.read().unwrap()[session_id];
        tokio::time::sleep_until(
            scheduled + std::time::Duration::from_secs(state.peon.config.interval_secs),
        )
        .await;
        run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
    }

    // Regression: persist skipped must not drop session from candidate pool (issue #87).
    #[tokio::test]
    async fn peon_loop_retries_when_persist_skipped_despite_terminal_inference() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let SkippedWriteFixture {
            state,
            calls,
            session_id,
            output,
            planted_at,
        } = skipped_write_fixture(dir.path());

        run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert!(calls[0].1.contains(output));
        }
        let updated_at = state
            .peon
            .last_output
            .read()
            .unwrap()
            .get(&session_id)
            .copied()
            .expect("last_output entry removed");
        assert!(
            updated_at >= planted_at,
            "skipped write must restart the retry delay"
        );

        // No new PTY output arrives between the two scheduler passes.
        pass_after_retry_delay(&state, &session_id).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "skipped write must retry the same output");
        assert!(calls[1].1.contains(output));
    }

    #[tokio::test]
    async fn peon_loop_stops_retrying_a_skipped_write_after_three_attempts() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let SkippedWriteFixture {
            state,
            calls,
            session_id,
            output,
            ..
        } = skipped_write_fixture(dir.path());

        run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
        pass_after_retry_delay(&state, &session_id).await;
        pass_after_retry_delay(&state, &session_id).await;
        assert_eq!(calls.lock().unwrap().len(), 3);

        // The third skipped write consumes the output: a stuck failure stops costing calls.
        pass_after_retry_delay(&state, &session_id).await;
        assert_eq!(
            calls.lock().unwrap().len(),
            3,
            "the same output must not be sent a fourth time"
        );

        // New output starts a fresh snapshot and a fresh set of attempts.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&session_id).unwrap();
            handle.runtime.peon_output_revision = handle.output_buffer.push("more output".into());
        }
        pass_after_retry_delay(&state, &session_id).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 4, "new output must be observed");
        assert!(calls[3].1.contains("more output"));
        assert!(
            !calls[3].1.contains(output),
            "the consumed output must not come back"
        );
    }

    #[tokio::test]
    async fn ordinary_investigation_output_refines_title_without_history_checkpoint() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let id = "ordinary-title-context";
        let mut state = test_app_state_with_workspace(dir.path());
        let calls = Arc::new(AtomicUsize::new(0));
        let mutable = Arc::get_mut(&mut state).unwrap();
        mutable.peon.config.interval_secs = 1;
        mutable.providers = providers::ProviderManager::for_tests(
            providers::ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: Some(providers::PeonSelection {
                    provider: "opencode".into(),
                    model: "test-model".into(),
                    reasoning_effort: None,
                    ollama_base_url: None,
                }),
                ollama_base_url: providers::default_ollama_base_url(),
                providers: vec![providers::ProviderSettingsEntry {
                    id: "opencode".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: providers::ProviderCapacityState::Healthy,
                    override_state: None,
                }],
            },
            vec![providers::FakeProvider::new("opencode")
                .stdout(r#"{"summary":"Repair login callback return URLs","confidence":0.9}"#)
                .with_counter(calls.clone())],
        );
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push(
            "The login callback discards the requested return URL during authentication".into(),
        );
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info: test_session_info(
                    id,
                    "Login redirect",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(24, 80),
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
                active_work_hook: false,
            },
        );
        let mut meta = test_session_metadata(
            id,
            "Login redirect",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.label_source = metadata::LabelSource::TerminalInput;
        meta.last_user_input = Some("fix login redirects".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state.peon.last_output.write().unwrap().insert(
            id.into(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(2),
        );
        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        let refined = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap()
                    .label_context_refined
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok();
        stop_test_peon_loop(task, shutdown).await;
        assert!(
            refined,
            "ordinary useful output must schedule contextual naming without a history checkpoint"
        );
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.label, "Repair login callback return URLs");
        assert!(
            stored.summary.is_none(),
            "title context must not loosen activity-history evidence"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn continuous_output_does_not_starve_workflow_observation() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let id = "continuous-output";
        let mut state = test_app_state_with_workspace(path);
        let mutable = Arc::get_mut(&mut state).unwrap();
        mutable.peon.config.interval_secs = 1;
        mutable.providers = providers::ProviderManager::for_tests(
            providers::ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: Some(providers::PeonSelection {
                    provider: "opencode".into(),
                    model: "test-model".into(),
                    reasoning_effort: None,
                    ollama_base_url: None,
                }),
                ollama_base_url: providers::default_ollama_base_url(),
                providers: vec![providers::ProviderSettingsEntry {
                    id: "opencode".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: providers::ProviderCapacityState::Healthy,
                    override_state: None,
                }],
            },
            vec![providers::FakeProvider::new("opencode").stdout(
                r#"{"observedStatus":"working","confidence":0.9,"workflowObservations":[{"kind":"obstacle","description":"Dependency download repeatedly fails","evidence":"dependency download failed","reportedImpact":"medium","confidence":0.9}]}"#,
            )],
        );
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut buffer = peon::RingBuffer::new(200);
        buffer.push("dependency download failed".into());
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info: test_session_info(id, "Test", path.display().to_string(), "running", "now"),
                kill_tx,
                output_buffer: buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(24, 80),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        let mut meta = test_session_metadata(
            id,
            "Test",
            path.display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle_phase = "active".into();
        meta.lifecycle = "alive".into();
        meta.connectivity = "online".into();
        meta.terminal_outcome = None;
        meta.final_observed_status_snapshot = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(id.into(), tokio::time::Instant::now());
        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        let observed = tokio::time::timeout(std::time::Duration::from_secs(35), async {
            loop {
                // Terminal redraws arrive more frequently than the quiet debounce.
                state
                    .peon
                    .last_output
                    .write()
                    .unwrap()
                    .insert(id.into(), tokio::time::Instant::now());
                if state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .workflow_observations
                    .session_observation_count(id)
                    .unwrap()
                    > 0
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await;
        stop_test_peon_loop(task, shutdown).await;
        assert!(
            observed.is_ok(),
            "continuous output prevented a grounded workflow observation"
        );
    }

    #[tokio::test]
    async fn peon_loop_runs_two_sessions_concurrently() {
        let _lease_guard = diagnostic_test_guard();
        let dir = tempfile::tempdir().unwrap();
        let entry_barrier = Arc::new(Barrier::new(3));
        let release_barrier = Arc::new(Barrier::new(3));

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: peon::PeonConfig {
                    harness: "unused".into(),
                    interval_secs: 1,
                    max_lines: 200,
                    idle_timeout_secs: 30,
                    final_scan_timeout_secs: 2,
                    enabled: true,
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "test-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".into(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .stdout(r#"{"observedStatus":"working","confidence":0.85}"#)
                    .with_barriers(entry_barrier.clone(), release_barrier.clone())],
            ),
        });

        let session_ids = ["peon-concurrent-a", "peon-concurrent-b"];
        for session_id in session_ids {
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let mut handle = crate::SessionHandle {
                info: crate::session_types::SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id,
                        "Test",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            handle.output_buffer.push("quiet output".into());
            state
                .sessions
                .lock()
                .unwrap()
                .insert(session_id.to_string(), handle);
            state.peon.last_output.write().unwrap().insert(
                session_id.to_string(),
                tokio::time::Instant::now() - std::time::Duration::from_secs(5),
            );
        }

        let (task, shutdown) = spawn_test_peon_loop(state.clone());
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let entry_barrier = entry_barrier.clone();
            tokio::task::spawn_blocking(move || entry_barrier.wait())
                .await
                .expect("entry barrier waiter should complete");
        })
        .await
        .expect("both provider calls should enter before the test deadline");

        {
            let diagnostics = state.peon.diagnostics.read().unwrap();
            for session_id in session_ids {
                let diagnostic = diagnostics
                    .get(session_id)
                    .expect("eligible session should have diagnostic state");
                assert_eq!(
                    diagnostic.snapshot.scheduler_state,
                    crate::session_types::PeonSchedulerState::InFlight
                );
                assert!(
                    diagnostic.snapshot.last_attempt_at.is_some(),
                    "dispatch starts the health deadline"
                );
                assert_eq!(diagnostic.snapshot.attempt_count, Some(1));
            }
        }

        let release_barrier_waiter = release_barrier.clone();
        tokio::task::spawn_blocking(move || release_barrier_waiter.wait())
            .await
            .expect("release barrier waiter should complete");
        stop_test_peon_loop(task, shutdown).await;
    }
}

#[cfg(test)]
mod sql_reservation_tests;

#[cfg(test)]
mod sql_finalization_history_tests;
#[cfg(test)]
mod sql_lifecycle_reservation_tests;

#[cfg(test)]
mod sql_runtime_ending_tests;

#[cfg(test)]
mod sql_ending_provider_tests;

#[cfg(test)]
mod sql_ending_evidence_tests;

#[cfg(test)]
mod sql_final_scan_tests;

#[cfg(test)]
mod sql_observation_batch_tests;
#[cfg(test)]
mod sql_observation_origin_tests;

#[cfg(test)]
mod sql_observation_assessment_tests;
