pub(crate) use super::claude_membership::JobEvidence;
use super::claude_process::{Owner, Root, Sample};
use super::observed_status::AttentionWriteToken;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindResult {
    Bound,
    Unchanged,
    Held,
    Rejected,
}

#[derive(Clone, Default)]
struct ResetReservation {
    acknowledged: bool,
    epoch_committed: bool,
    prompt_tuple_clear_applied: bool,
    candidate_native_session_id: Option<String>,
    retired_native_session_id: Option<String>,
    reset_submission_input_sequence: Option<u64>,
    superseded: Option<Box<ResetReservation>>,
    created_at: chrono::DateTime<chrono::Utc>,
    queued_prompt_wait: Option<QueuedPromptWait>,
    /// What the session showed when a SQL workspace began this reset.
    attention: Option<AttentionWriteToken>,
    /// A prompt was open when this acknowledged reset ended its authority.
    ended_prompt: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueuedPromptWait {
    pub(crate) notification_type: String,
    pub(crate) prompt_kind: super::session_runtime::RuntimePromptKind,
    pub(crate) observed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) receipt_sequence: u64,
    pub(crate) committed_input_sequence: u64,
    pub(crate) cwd: Option<String>,
}

impl QueuedPromptWait {
    pub(crate) fn superseded_by_committed_input(
        &self,
        current_sequence: u64,
        reset_submission_input_sequence: Option<u64>,
    ) -> bool {
        if current_sequence == self.committed_input_sequence {
            return false;
        }
        let reset_input_only_advance =
            reset_submission_input_sequence.is_some_and(|reset_sequence| {
                reset_sequence == current_sequence
                    && self.committed_input_sequence.checked_add(1) == Some(reset_sequence)
            });
        !reset_input_only_advance
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResetCommit {
    pub(crate) native_session_id: Option<String>,
    pub(crate) queued_prompt_wait: Option<QueuedPromptWait>,
    pub(crate) reset_submission_input_sequence: Option<u64>,
}

#[derive(Clone, Default, Debug)]
struct AuthorityInstance(Arc<()>);
impl PartialEq for AuthorityInstance {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for AuthorityInstance {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AuthoritySnapshot {
    instance: AuthorityInstance,
    epoch: u64,
    native_session_id: Option<String>,
    revoked: bool,
    active: bool,
    reset_pending: bool,
}

pub(super) const CLAUDE_CLEAR_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Copy)]
struct ClearEnd {
    at: std::time::Instant,
    root_matched: bool,
    inventory_start: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ClearComparison {
    pub(crate) root_matched: bool,
    pub(crate) inventory_matched: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TaskPresence {
    Busy,
    Empty,
    Unknown,
}

impl TaskPresence {
    fn busy(self) -> Option<bool> {
        match self {
            Self::Busy => Some(true),
            Self::Empty => Some(false),
            Self::Unknown => None,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub(crate) enum ClaudeJobs {
    SubagentStart { agent: String },
    SubagentStop { agent: String, tasks: TaskPresence },
    Stop { tasks: TaskPresence },
}

pub(crate) struct JobObservation {
    pub(crate) evidence: JobEvidence,
    pub(crate) active: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) completion: Option<Completion>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(Clone)]
pub(crate) struct Completion {
    marker: std::sync::Weak<()>,
    pub(super) active: bool,
    pub(super) empty_parent: bool,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl Completion {
    #[cfg(test)]
    pub(crate) fn has_empty_parent(&self) -> bool {
        self.empty_parent
    }

    pub(super) fn current(&self) -> bool {
        self.marker.strong_count() != 0
    }
}

// Linkable only within the launch. No Debug, serialization or persistence.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ClaudePrompt([u8; 32]);

impl ClaudePrompt {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        if value.len() != 64 || value.bytes().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let mut digest = [0; 32];
        hex::decode_to_slice(value, &mut digest).ok()?;
        Some(Self(digest))
    }

    #[cfg(test)]
    pub(crate) fn fixture(n: u8) -> Option<Self> {
        Some(Self([n; 32]))
    }
}

// Job reports sample the local prompt receipt counter without advancing it.
// Any gap, other job, or submission consumes the possible continuation.
#[derive(Default, PartialEq)]
enum Continuation {
    #[default]
    None,
    Started(u64),
    Waiting(u64),
    Finished(u64),
}

pub(crate) enum Submission {
    Bound,
    Duplicate,
    Unbound,
}

#[derive(Default)]
struct ClaudePrompts {
    continuation: Continuation,
    seen: HashSet<ClaudePrompt>,
    current: Option<ClaudePrompt>,
    bound_receipt: Option<u64>,
    input: u64,
    uncertain_at_input: Option<u64>,
}

impl ClaudePrompts {
    fn matches(&self, prompt: Option<ClaudePrompt>, input: u64) -> bool {
        prompt.is_some() && self.current == prompt && self.input == input
    }

    // Only a fresh, unambiguous submission can recover a disputed comparison.
    // Remember even rejected IDs so they cannot be replayed against later input.
    fn submit(&mut self, prompt: Option<ClaudePrompt>, input: u64, receipt: u64) -> bool {
        let continuation = matches!(std::mem::take(&mut self.continuation),
            Continuation::Finished(previous) if previous.checked_add(1) == Some(receipt)
                && self.input == input);
        if self.matches(prompt, input) {
            return false;
        }
        let fresh = prompt.is_some_and(|id| self.seen.len() < 256 && self.seen.insert(id));
        let adjacent = self.input.checked_add(1) == Some(input);
        self.input = self.input.max(input);
        self.current = prompt.filter(|_| fresh && (adjacent || continuation));
        self.bound_receipt = self.current.map(|_| receipt);
        if self.current.is_some()
            && (continuation || self.uncertain_at_input.is_some_and(|prior| input > prior))
        {
            self.uncertain_at_input = None;
        }
        true
    }
}

#[derive(Default)]
struct SessionAuthority {
    instance: AuthorityInstance,
    harness_id: String,
    generation: String,
    native_session_id: Option<String>,
    revoked: bool,
    active: bool,
    epoch: u64,
    reset: Option<ResetReservation>,
    // Comparison only. Never included in authority or persistence decisions.
    claude_jobs: super::claude_membership::Membership,
    claude_prompts: ClaudePrompts,
    native_requested: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    completion: Option<Arc<()>>,
    claude_root: Option<Root>,
    claude_clear_end: Option<ClearEnd>,
    reset_retry_scheduled: bool,
    reset_retry_requested: bool,
}

fn reset_commit_pending(entry: &SessionAuthority, reset: &ResetReservation) -> bool {
    reset.acknowledged
        && (!reset.epoch_committed
            || reset.queued_prompt_wait.is_some()
            || reset
                .candidate_native_session_id
                .as_ref()
                .is_some_and(|candidate| entry.native_session_id.as_ref() != Some(candidate)))
}

impl SessionAuthority {
    fn matches_claude_launch(&self, generation: &str, native: &str) -> bool {
        !self.revoked
            && self.harness_id == "claude-code"
            && self.generation == generation
            && self.reset.is_none()
            && self.native_session_id.as_deref() == Some(native)
    }

    fn matches_root(&self, sample: &Sample) -> bool {
        sample.epoch == self.epoch
            && self
                .claude_root
                .as_ref()
                .is_some_and(|root| root.matches(sample))
    }
}

/// Process-local prompt authority for Claude Code and GitHub Copilot CLI.
///
/// Authority is deliberately not persisted. A sidecar restart therefore
/// cannot restore a generation or the native identity that was bound to it.
#[derive(Default)]
pub(crate) struct PromptAuthorityRegistry {
    sessions: Mutex<HashMap<String, SessionAuthority>>,
}

impl PromptAuthorityRegistry {
    #[cfg(test)]
    pub(crate) fn issue(&self, session_id: &str, harness_id: &str, generation: &str) {
        self.issue_with_native_id(session_id, harness_id, generation, None);
    }

    pub(crate) fn issue_with_native_id(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: Option<&str>,
    ) {
        self.sessions.lock().unwrap().insert(
            session_id.to_string(),
            SessionAuthority {
                harness_id: harness_id.to_string(),
                generation: generation.to_string(),
                native_session_id: native_session_id.map(str::to_owned),
                ..SessionAuthority::default()
            },
        );
    }

    pub(crate) fn request_native(&self, id: &str, generation: &str) {
        if let Some(e) =
            self.sessions.lock().unwrap().get_mut(id).filter(|e| {
                e.generation == generation && !e.revoked && e.harness_id == "claude-code"
            })
        {
            e.native_requested = true;
        }
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn native_requested(&self, id: &str, generation: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.generation == generation && !e.revoked && e.native_requested)
    }
    pub(crate) fn claude_work_pending(&self, id: &str, generation: &str, native: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.matches_claude_launch(generation, native) && e.claude_jobs.active())
    }

    pub(crate) fn generation_matches(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
    ) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| {
                !entry.revoked && entry.harness_id == harness_id && entry.generation == generation
            })
    }

    pub(crate) fn generation_for_launch(&self, session_id: &str) -> Option<(String, String)> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .and_then(|entry| {
                (!entry.revoked).then(|| (entry.harness_id.clone(), entry.generation.clone()))
            })
    }

    pub(super) fn attach_claude_root(
        &self,
        session_id: &str,
        generation: &str,
        child: &dyn portable_pty::Child,
    ) -> Option<Owner> {
        let (root, owner) = Root::capture(child)?;
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session_id)?;
        if entry.revoked
            || entry.harness_id != "claude-code"
            || entry.generation != generation
            || entry.claude_root.is_some()
        {
            return None;
        }
        entry.claude_root = Some(root);
        Some(owner)
    }

    pub(crate) fn sample_claude_root(&self, session_id: &str, generation: &str) -> Option<Sample> {
        let (root, epoch) = {
            let sessions = self.sessions.lock().unwrap();
            let entry = sessions.get(session_id)?;
            if entry.revoked || entry.generation != generation || entry.reset.is_some() {
                return None;
            }
            (entry.claude_root.clone()?, entry.epoch)
        };
        root.sample(epoch)
    }

    #[cfg(all(target_os = "macos", any(test, target_arch = "aarch64")))]
    pub(super) fn inventory_eligible(
        &self,
        session: &str,
        generation: &str,
        native: &str,
        end: bool,
        sample: &Sample,
    ) -> bool {
        let sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get(session) else {
            return false;
        };
        if entry.revoked
            || entry.generation != generation
            || entry.harness_id != "claude-code"
            || entry.reset.is_some()
            || !entry.matches_root(sample)
        {
            return false;
        }
        let pending = entry
            .claude_clear_end
            .filter(|receipt| receipt.at.elapsed() < CLAUDE_CLEAR_WINDOW);
        let Some(bound) = entry.native_session_id.as_deref() else {
            return false;
        };
        if end {
            native == bound && pending.is_none()
        } else {
            native != bound
                && pending.is_some_and(|r| r.inventory_start.is_some() && sample.at >= r.at)
        }
    }

    // Snapshot before dispatch so a hook during PTY delivery supersedes
    // this request. Escape itself never certifies an empty parent Stop.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn claude_escape(
        &self,
        session: &str,
        data: &str,
        sensitive: bool,
    ) -> Option<(String, String, Completion)> {
        if sensitive || data != "\x1b" {
            return None;
        }
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session)?;
        if entry.revoked
            || entry.harness_id != "claude-code"
            || entry.reset.is_some()
            || entry.claude_root.is_none()
        {
            return None;
        }
        let native = entry.native_session_id.clone()?;
        entry.claude_prompts.continuation = Continuation::None;
        let marker = entry.completion.get_or_insert_with(|| Arc::new(()));
        Some((
            entry.generation.clone(),
            native,
            Completion {
                marker: Arc::downgrade(marker),
                active: entry.claude_jobs.active(),
                empty_parent: false,
            },
        ))
    }

    // Never clears child membership or supplies readiness. Distinguish a
    // duplicate delivery from a submission we cannot correlate to input.
    pub(crate) fn claude_submission(
        &self,
        session: &str,
        generation: &str,
        native: &str,
        (input, receipt): (u64, u64),
        prompt: Option<ClaudePrompt>,
    ) -> Submission {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session) else {
            return Submission::Duplicate;
        };
        if !entry.matches_claude_launch(generation, native) {
            return Submission::Duplicate;
        }
        if entry.claude_prompts.submit(prompt, input, receipt) {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                entry.completion = None;
            }
        }
        // SQL revalidates the same receipt. Another delivery of the same
        // digest has a new receipt and must not resurrect completed work.
        if !entry.claude_prompts.matches(prompt, input) {
            Submission::Unbound
        } else if entry.claude_prompts.bound_receipt == Some(receipt) {
            Submission::Bound
        } else {
            Submission::Duplicate
        }
    }

    // Arrival order is not a trusted execution sequence. This can only
    // report positive work evidence, never readiness or a prompt decision.
    pub(crate) fn observe_claude_jobs(
        &self,
        session: &str,
        generation: &str,
        native: &str,
        event: ClaudeJobs,
        prompt: Option<ClaudePrompt>,
        (committed_input, receipt): (u64, u64),
    ) -> Option<JobObservation> {
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session)?;
        if !entry.matches_claude_launch(generation, native) {
            return None;
        }
        let jobs = &mut entry.claude_jobs;
        let prompts = &mut entry.claude_prompts;
        let current = prompts.matches(prompt, committed_input);
        let previous = std::mem::take(&mut prompts.continuation);
        let was_active = jobs.active();
        if let ClaudeJobs::SubagentStart { agent } | ClaudeJobs::SubagentStop { agent, .. } = &event
        {
            if agent.len() != 64
                || !agent
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return None;
            }
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let stopped = !matches!(event, ClaudeJobs::SubagentStart { .. });
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let empty_parent = matches!(
            event,
            ClaudeJobs::Stop {
                tasks: TaskPresence::Empty
            }
        );
        // Even a valid start we cannot track supersedes a pending read.
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            entry.completion = stopped.then(|| Arc::new(()));
        }
        // Old child finishes still retire the child, but their snapshot cannot
        // clear work from another prompt. Legacy launches retain job tracking.
        let prior_tasks = jobs.tasks;
        let evidence = match event {
            ClaudeJobs::SubagentStart { agent } => jobs.start(agent)?,
            ClaudeJobs::SubagentStop { agent, tasks } => jobs.stop(agent, tasks.busy()),
            ClaudeJobs::Stop { tasks } => jobs.parent_stop(tasks.busy()),
        };
        // Only a single, uninterrupted delegation can explain a new prompt
        // without input. Preserve busy tasks until that prompt reports a Stop.
        if current && !jobs.ambiguous_start {
            prompts.continuation = match evidence {
                JobEvidence::Started if !was_active && prompts.uncertain_at_input.is_none() => {
                    Continuation::Started(receipt)
                }
                JobEvidence::ParentStop
                    if previous == Continuation::Started(receipt) && jobs.tasks == Some(true) =>
                {
                    Continuation::Waiting(receipt)
                }
                JobEvidence::MatchedStop
                    if previous == Continuation::Waiting(receipt) && jobs.tasks == Some(true) =>
                {
                    Continuation::Finished(receipt)
                }
                _ => Continuation::None,
            };
        }
        // A known older prompt can settle its child, never the current
        // snapshot. A missing or unseen digest can still mean live work.
        let retired = prompts.current.is_some()
            && prompt != prompts.current
            && prompt.is_some_and(|id| prompts.seen.contains(&id));
        if retired {
            jobs.tasks = prior_tasks;
        } else {
            if matches!(evidence, JobEvidence::ParentStop | JobEvidence::MatchedStop)
                && jobs.tasks != Some(false)
            {
                prompts.uncertain_at_input = Some(committed_input);
            }
            // Retaining an older busy flag is not itself a new dispute.
            if !current && !prompts.seen.is_empty() && prior_tasks == Some(true) {
                jobs.tasks = prior_tasks;
            }
        }
        let active = jobs.active();
        Some(JobObservation {
            evidence,
            active,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            completion: entry.completion.as_ref().map(|marker| Completion {
                marker: Arc::downgrade(marker),
                active,
                empty_parent: empty_parent
                    && !jobs.ambiguous_start
                    && current
                    && prompts.uncertain_at_input.is_none(),
            }),
        })
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn claude_jobs_active(&self, id: &str) -> bool {
        self.sessions.lock().unwrap()[id].claude_jobs.active()
    }

    pub(crate) fn observe_claude_clear_start(
        &self,
        session_id: &str,
        generation: &str,
        native_id: &str,
        sample: Option<Sample>,
    ) -> Option<ClearComparison> {
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session_id)?;
        if entry.revoked
            || entry.harness_id != "claude-code"
            || entry.generation != generation
            || entry.reset.is_some()
            || entry.native_session_id.as_deref()? == native_id
        {
            return None;
        }
        let end = entry.claude_clear_end.take()?;
        if end.at.elapsed() >= CLAUDE_CLEAR_WINDOW {
            return None;
        }
        let matched =
            sample.filter(|s| end.root_matched && s.at >= end.at && entry.matches_root(s));
        Some(ClearComparison {
            root_matched: matched.is_some(),
            inventory_matched: end.inventory_start.is_some()
                && matched.and_then(|s| s.inventory_start) == end.inventory_start,
        })
    }

    pub(crate) fn observe_claude_clear_end(
        &self,
        session_id: &str,
        generation: &str,
        native_id: &str,
        now: std::time::Instant,
        sample: Option<Sample>,
    ) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        if entry.revoked
            || entry.harness_id != "claude-code"
            || entry.generation != generation
            || entry.reset.is_some()
            || entry.native_session_id.as_deref() != Some(native_id)
        {
            return false;
        }
        // A duplicate end cannot extend the comparison window. Issuing a
        // generation replaces this entry and a typed reset invalidates it.
        if entry
            .claude_clear_end
            .is_none_or(|end| now.saturating_duration_since(end.at) >= CLAUDE_CLEAR_WINDOW)
        {
            let matched = sample.filter(|s| entry.matches_root(s));
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                entry.completion = None;
            }
            entry.claude_clear_end = Some(ClearEnd {
                at: now,
                root_matched: matched.is_some(),
                inventory_start: matched.and_then(|s| s.inventory_start),
            });
        }
        true
    }

    pub(crate) fn register_native_id(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: &str,
        lifecycle_reset: bool,
        observed_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> BindResult {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return BindResult::Rejected;
        };
        if entry.revoked
            || entry.harness_id != harness_id
            || entry.generation != generation
            || native_session_id.is_empty()
        {
            return BindResult::Rejected;
        }
        match entry.native_session_id.as_deref() {
            None => {
                if entry.reset.is_none() {
                    entry.native_session_id = Some(native_session_id.to_string());
                    return BindResult::Bound;
                }
                let Some(reset) = entry.reset.as_mut() else {
                    unreachable!();
                };
                if reset.retired_native_session_id.as_deref() == Some(native_session_id) {
                    return BindResult::Rejected;
                }
                if reset.candidate_native_session_id.as_deref() == Some(native_session_id) {
                    return BindResult::Held;
                }
                if !lifecycle_reset
                    || (entry.harness_id == "copilot"
                        && observed_at.is_none_or(|timestamp| timestamp <= reset.created_at))
                {
                    return BindResult::Rejected;
                }
                match reset.candidate_native_session_id.as_deref() {
                    Some(candidate) if candidate != native_session_id => BindResult::Rejected,
                    _ => {
                        reset.candidate_native_session_id = Some(native_session_id.to_string());
                        BindResult::Held
                    }
                }
            }
            Some(current) if current == native_session_id && entry.reset.is_none() => {
                BindResult::Unchanged
            }
            Some(current)
                if current == native_session_id
                    && entry.reset.as_ref().is_some_and(|reset| {
                        reset.epoch_committed
                            && reset.candidate_native_session_id.as_deref()
                                == Some(native_session_id)
                    }) =>
            {
                BindResult::Unchanged
            }
            Some(current) if current == native_session_id => {
                if entry.reset.as_ref().is_some_and(|reset| {
                    !reset.acknowledged
                        && reset.candidate_native_session_id.as_deref() == Some(native_session_id)
                }) {
                    BindResult::Held
                } else {
                    BindResult::Rejected
                }
            }
            Some(_)
                if entry.reset.as_ref().is_some_and(|reset| {
                    reset.candidate_native_session_id.as_deref() == Some(native_session_id)
                }) =>
            {
                BindResult::Held
            }
            Some(_) if lifecycle_reset => {
                let Some(reset) = entry.reset.as_mut() else {
                    return BindResult::Rejected;
                };
                if entry.harness_id == "copilot"
                    && observed_at.is_none_or(|timestamp| timestamp <= reset.created_at)
                {
                    return BindResult::Rejected;
                }
                match reset.candidate_native_session_id.as_deref() {
                    Some(candidate) if candidate != native_session_id => {
                        return BindResult::Rejected
                    }
                    None => reset.candidate_native_session_id = Some(native_session_id.to_string()),
                    _ => {}
                }
                BindResult::Held
            }
            Some(_) => BindResult::Rejected,
        }
    }

    pub(crate) fn reserve_reset(&self, session_id: &str, harness_id: &str, command: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        let accepted_command = match harness_id {
            "claude-code" => command == "/clear",
            "copilot" => matches!(command, "/clear" | "/new"),
            _ => false,
        };
        let superseded = entry.reset.as_ref().filter(|reset| {
            reset.acknowledged
                && reset.epoch_committed
                && reset.candidate_native_session_id.is_none()
        });
        if entry.revoked
            || entry.harness_id != harness_id
            || (entry.native_session_id.is_none() && superseded.is_none())
            || !accepted_command
            || entry.reset.as_ref().is_some_and(|reset| {
                !(reset.acknowledged
                    && reset.epoch_committed
                    && reset.candidate_native_session_id.is_none())
            })
        {
            return false;
        }
        let retired_native_session_id = entry
            .native_session_id
            .clone()
            .or_else(|| superseded.and_then(|reset| reset.retired_native_session_id.clone()));
        let previous = superseded.cloned().map(|mut reset| {
            // Cancellation only needs to restore the immediately previous
            // reservation. Keeping its own predecessor creates an unbounded
            // chain across repeated candidate-free resets.
            reset.superseded = None;
            Box::new(reset)
        });
        entry.claude_clear_end = None;
        entry.claude_jobs = Default::default();
        entry.claude_prompts = Default::default();
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            entry.completion = None;
        }
        entry.reset = Some(ResetReservation {
            retired_native_session_id,
            superseded: previous,
            created_at: chrono::Utc::now(),
            ..ResetReservation::default()
        });
        true
    }

    pub(crate) fn acknowledge_reset(&self, session_id: &str) -> Option<Option<String>> {
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session_id)?;
        if entry.revoked {
            return None;
        }
        let reset = entry.reset.as_mut()?;
        reset.acknowledged = true;
        Some(reset.candidate_native_session_id.clone())
    }

    pub(crate) fn complete_reset(&self, session_id: &str) -> Option<ResetCommit> {
        let mut sessions = self.sessions.lock().unwrap();
        let entry = sessions.get_mut(session_id)?;
        let reset = entry.reset.as_mut()?;
        if !reset.acknowledged {
            return None;
        }
        let reset_submission_input_sequence = reset.reset_submission_input_sequence;
        if reset.candidate_native_session_id.is_none() {
            if reset.epoch_committed {
                return Some(ResetCommit {
                    native_session_id: None,
                    queued_prompt_wait: None,
                    reset_submission_input_sequence,
                });
            }
            reset.epoch_committed = true;
            entry.epoch = entry.epoch.saturating_add(1);
            entry.native_session_id = None;
            entry.active = false;
            return Some(ResetCommit {
                native_session_id: None,
                queued_prompt_wait: None,
                reset_submission_input_sequence,
            });
        }
        let candidate = reset.candidate_native_session_id.clone()?;
        let queued_prompt_wait = reset.queued_prompt_wait.clone();
        entry.native_session_id = Some(candidate.clone());
        if !reset.epoch_committed {
            entry.epoch = entry.epoch.saturating_add(1);
        }
        reset.epoch_committed = true;
        if queued_prompt_wait.is_none() {
            entry.reset = None;
        }
        entry.active = false;
        Some(ResetCommit {
            native_session_id: Some(candidate),
            queued_prompt_wait,
            reset_submission_input_sequence,
        })
    }

    pub(crate) fn reset_prompt_tuple_clear_applied(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .and_then(|entry| entry.reset.as_ref())
            .is_some_and(|reset| reset.prompt_tuple_clear_applied)
    }

    pub(crate) fn mark_reset_prompt_tuple_clear_applied(&self, session_id: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(reset) = sessions
            .get_mut(session_id)
            .and_then(|entry| entry.reset.as_mut())
        else {
            return false;
        };
        if !reset.acknowledged {
            return false;
        }
        reset.prompt_tuple_clear_applied = true;
        true
    }

    /// The attention this reset ends. Only the first call sets it, so a retry
    /// cannot mistake something newer for the old conversation's.
    pub(crate) fn note_reset_attention(
        &self,
        session_id: &str,
        shown: Option<AttentionWriteToken>,
    ) -> Option<AttentionWriteToken> {
        let mut sessions = self.sessions.lock().unwrap();
        let reset = sessions.get_mut(session_id)?.reset.as_mut()?;
        if reset.attention.is_none() {
            reset.attention = shown;
        }
        reset.attention.clone()
    }

    pub(crate) fn note_reset_submission_input_sequence(
        &self,
        session_id: &str,
        input_sequence: u64,
    ) {
        if let Some(reset) = self
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .and_then(|entry| entry.reset.as_mut())
        {
            reset.reset_submission_input_sequence = Some(input_sequence);
        }
    }

    pub(crate) fn reset_acknowledged(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| entry.reset.as_ref().is_some_and(|reset| reset.acknowledged))
    }

    pub(crate) fn deactivate_for_reset(&self, session_id: &str) {
        if let Some(entry) = self.sessions.lock().unwrap().get_mut(session_id) {
            if let Some(reset) = entry.reset.as_mut().filter(|_| !entry.revoked) {
                reset.ended_prompt |= entry.active;
                entry.active = false;
            }
        }
    }

    /// A reset ended a prompt that may still be saved and shown.
    pub(crate) fn reset_owes_prompt_clear(&self, session_id: &str) -> bool {
        let sessions = self.sessions.lock().unwrap();
        sessions
            .get(session_id)
            .and_then(|entry| entry.reset.as_ref())
            .is_some_and(|reset| reset.ended_prompt && !reset.prompt_tuple_clear_applied)
    }

    pub(crate) fn finish_queued_prompt_wait(
        &self,
        session_id: &str,
        receipt_sequence: u64,
    ) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        let Some(reset) = entry.reset.as_ref() else {
            return false;
        };
        if !reset.epoch_committed
            || !reset
                .queued_prompt_wait
                .as_ref()
                .is_some_and(|queued| queued.receipt_sequence == receipt_sequence)
        {
            return false;
        }
        entry.reset = None;
        true
    }

    pub(crate) fn acknowledged_candidate_matches(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: &str,
    ) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| {
                !entry.revoked
                    && entry.harness_id == harness_id
                    && entry.generation == generation
                    && entry.reset.as_ref().is_some_and(|reset| {
                        reset.acknowledged
                            && reset.candidate_native_session_id.as_deref()
                                == Some(native_session_id)
                    })
            })
    }

    pub(crate) fn queue_prompt_wait(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: &str,
        notification_type: &str,
        observed_at: Option<chrono::DateTime<chrono::Utc>>,
        receipt_sequence: u64,
        committed_input_sequence: u64,
        cwd: Option<&str>,
    ) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        if entry.revoked || entry.harness_id != harness_id || entry.generation != generation {
            return false;
        }
        let Some(reset) = entry.reset.as_mut() else {
            return false;
        };
        if reset.candidate_native_session_id.as_deref() != Some(native_session_id) {
            return false;
        }
        if let Some(previous) = reset.queued_prompt_wait.as_ref() {
            match (previous.observed_at, observed_at) {
                (Some(previous), Some(current))
                    if current > previous
                        || (current == previous
                            && receipt_sequence
                                > reset
                                    .queued_prompt_wait
                                    .as_ref()
                                    .expect("queued prompt exists")
                                    .receipt_sequence) => {}
                (None, None)
                    if reset
                        .queued_prompt_wait
                        .as_ref()
                        .is_some_and(|previous| receipt_sequence > previous.receipt_sequence) => {}
                _ => return false,
            }
        }
        let prompt_kind = super::session_runtime::RuntimePromptKind::for_notification(
            harness_id,
            reset
                .queued_prompt_wait
                .as_ref()
                .filter(|previous| {
                    !previous.superseded_by_committed_input(
                        committed_input_sequence,
                        reset.reset_submission_input_sequence,
                    )
                })
                .map(|previous| previous.prompt_kind),
            notification_type,
        );
        reset.queued_prompt_wait = Some(QueuedPromptWait {
            notification_type: notification_type.to_string(),
            prompt_kind,
            observed_at,
            receipt_sequence,
            committed_input_sequence,
            cwd: cwd.filter(|cwd| !cwd.is_empty()).map(str::to_owned),
        });
        true
    }

    pub(crate) fn cancel_reset(&self, session_id: &str) {
        if let Some(entry) = self.sessions.lock().unwrap().get_mut(session_id) {
            entry.reset = entry
                .reset
                .take()
                .and_then(|reset| reset.superseded.map(|old| *old));
        }
    }

    pub(crate) fn native_id_matches(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: &str,
    ) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| {
                !entry.revoked
                    && entry.harness_id == harness_id
                    && entry.generation == generation
                    && (entry.reset.is_none()
                        || entry.reset.as_ref().is_some_and(|reset| {
                            reset.epoch_committed
                                && reset.candidate_native_session_id.as_deref()
                                    == Some(native_session_id)
                        }))
                    && entry.native_session_id.as_deref() == Some(native_session_id)
            })
    }

    pub(crate) fn activate(
        &self,
        session_id: &str,
        harness_id: &str,
        generation: &str,
        native_session_id: &str,
    ) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        if entry.revoked
            || entry.harness_id != harness_id
            || entry.generation != generation
            || entry.native_session_id.as_deref() != Some(native_session_id)
        {
            return false;
        }
        entry.active = true;
        true
    }

    /// Runs a bounded in-memory callback with the issued identity/reset snapshot
    /// held current against every registry mutation, including raw removals.
    /// The callback must not re-enter this registry or perform I/O or waits.
    pub(crate) fn with_snapshot<T>(
        &self,
        session_id: &str,
        apply: impl FnOnce(Option<AuthoritySnapshot>) -> T,
    ) -> T {
        let sessions = self.sessions.lock().unwrap();
        let snapshot = sessions.get(session_id).map(|entry| AuthoritySnapshot {
            instance: entry.instance.clone(),
            epoch: entry.epoch,
            native_session_id: entry.native_session_id.clone(),
            revoked: entry.revoked,
            active: entry.active,
            reset_pending: entry.reset.is_some(),
        });
        let result = apply(snapshot);
        drop(sessions);
        result
    }

    pub(crate) fn is_active(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| entry.active && !entry.revoked)
    }

    pub(crate) fn identity_reset_pending(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| entry.reset.is_some())
    }

    pub(crate) fn reset_commit_pending(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|entry| {
                entry
                    .reset
                    .as_ref()
                    .is_some_and(|reset| reset_commit_pending(entry, reset))
            })
    }

    pub(crate) fn schedule_reset_retry(&self, session_id: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        let pending = entry
            .reset
            .as_ref()
            .is_some_and(|reset| reset_commit_pending(entry, reset));
        if !pending {
            return false;
        }
        if entry.reset_retry_scheduled {
            entry.reset_retry_requested = true;
            return false;
        }
        entry.reset_retry_scheduled = true;
        true
    }

    pub(crate) fn finish_reset_retry(&self, session_id: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(entry) = sessions.get_mut(session_id) else {
            return false;
        };
        let pending = entry
            .reset
            .as_ref()
            .is_some_and(|reset| reset_commit_pending(entry, reset));
        if pending && entry.reset_retry_requested {
            entry.reset_retry_requested = false;
            return true;
        }
        entry.reset_retry_scheduled = false;
        entry.reset_retry_requested = false;
        false
    }

    pub(crate) fn revoke(&self, session_id: &str, generation: &str) {
        let mut sessions = self.sessions.lock().unwrap();
        if let Some(entry) = sessions.get_mut(session_id) {
            if entry.generation == generation {
                entry.revoked = true;
                entry.claude_root = None;
                entry.claude_clear_end = None;
                entry.claude_jobs = Default::default();
                entry.claude_prompts = Default::default();
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                {
                    entry.completion = None;
                }
                entry.active = false;
                entry.reset = None;
            }
        }
    }

    pub(crate) fn remove(&self, session_id: &str) {
        self.sessions.lock().unwrap().remove(session_id);
    }

    pub(crate) fn remove_if_generation(&self, session_id: &str, generation: &str) {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions
            .get(session_id)
            .is_some_and(|entry| entry.generation == generation)
        {
            sessions.remove(session_id);
        }
    }

    #[cfg(test)]
    pub(crate) fn epoch(&self, session_id: &str) -> Option<u64> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .map(|entry| entry.epoch)
    }
}

pub(crate) fn registry() -> &'static PromptAuthorityRegistry {
    static REGISTRY: std::sync::OnceLock<PromptAuthorityRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(PromptAuthorityRegistry::default)
}

#[cfg(test)]
mod tests {
    use super::{BindResult, PromptAuthorityRegistry};

    #[test]
    fn claude_prompt_history_withholds_idle_on_gaps_conflicts_and_exhaustion() {
        use super::{ClaudePrompt, ClaudePrompts};
        let mut prompts = ClaudePrompts::default();
        let a = ClaudePrompt::fixture(1);
        let b = ClaudePrompt::fixture(2);
        assert!(ClaudePrompt::parse(&"A".repeat(64)).is_none());
        assert!(ClaudePrompt::parse(&"g".repeat(64)).is_none());
        assert!(ClaudePrompt::parse("abc").is_none());
        prompts.submit(a, 2, 0);
        assert!(!prompts.matches(a, 2));
        prompts.submit(b, 3, 0);
        assert!(prompts.matches(b, 3));
        prompts.submit(None, 3, 0);
        assert!(!prompts.matches(b, 3));
        prompts.submit(a, 4, 0);
        assert!(!prompts.matches(a, 4));
        let mut prompts = ClaudePrompts::default();
        for n in 0..=255u8 {
            let id = ClaudePrompt::fixture(n);
            let input = u64::from(n) + 1;
            prompts.submit(id, input, 0);
            assert!(prompts.matches(id, input));
        }
        let other = ClaudePrompt::parse(&"ab01".repeat(16));
        assert!(other.is_some());
        prompts.submit(other, 257, 0);
        assert!(!prompts.matches(other, 257));
        assert_eq!(prompts.seen.len(), 256);
    }

    #[test]
    fn claude_automatic_continuation_requires_uninterrupted_evidence() {
        use super::{ClaudeJobs::*, ClaudePrompt, TaskPresence::*};
        for case in [
            "overlap",
            "wrong child",
            "missing digest",
            "unknown snapshot",
            "duplicate stop",
            "receipt gap",
            "queued submit",
            "duplicate submit",
            "second continuation",
            "valid",
        ] {
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "gen", Some("native"));
            let a = ClaudePrompt::fixture(1);
            let b = ClaudePrompt::fixture(2);
            let submit = |prompt, receipt| {
                registry.claude_submission("s", "gen", "native", (1, receipt), prompt)
            };
            let report = |event, prompt| {
                registry
                    .observe_claude_jobs("s", "gen", "native", event, prompt, (1, 5))
                    .unwrap()
            };
            submit(a, 5);
            report(
                SubagentStart {
                    agent: "a".repeat(64),
                },
                a,
            );
            if case == "overlap" {
                report(
                    SubagentStart {
                        agent: "b".repeat(64),
                    },
                    a,
                );
            }
            report(Stop { tasks: Busy }, a);
            let finish = || SubagentStop {
                agent: if case == "wrong child" { "b" } else { "a" }.repeat(64),
                tasks: if case == "unknown snapshot" {
                    Unknown
                } else {
                    Busy
                },
            };
            report(finish(), if case == "missing digest" { None } else { a });
            match case {
                "duplicate stop" => {
                    report(finish(), a);
                }
                "duplicate submit" => {
                    submit(a, 6);
                }
                _ => {}
            }
            submit(
                b,
                match case {
                    "receipt gap" => 7,
                    "queued submit" => 5,
                    _ => 6,
                },
            );
            if case == "second continuation" {
                submit(ClaudePrompt::fixture(3), 7);
            }
            let sessions = registry.sessions.lock().unwrap();
            let prompts = &sessions["s"].claude_prompts;
            assert_eq!(prompts.current.is_some(), case == "valid", "{case}");
            assert_eq!(
                prompts.uncertain_at_input.is_none(),
                matches!(case, "valid" | "second continuation"),
                "{case}"
            );
        }
    }
    #[test]
    fn claude_jobs_distinguish_replays_from_a_matched_stop() {
        use super::{ClaudeJobs::*, JobEvidence::*, TaskPresence::*};
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("old"));
        let report = |event| registry.observe_claude_jobs("s", "gen", "old", event, None, (0, 0));
        let start = |id: &str| SubagentStart {
            agent: id.repeat(64),
        };
        let stop = |id: &str, tasks| SubagentStop {
            agent: id.repeat(64),
            tasks,
        };
        let check = |event, expected, active| {
            let observation = report(event).unwrap();
            assert_eq!(observation.evidence, expected);
            assert_eq!(observation.active, active);
        };
        check(Stop { tasks: Busy }, ParentStop, true);
        check(stop("a", Empty), UnmatchedStop, true);
        assert!(report(start("a")).is_none());
        check(stop("a", Empty), RepeatedStop, true);
        check(start("b"), Started, true);
        check(start("b"), RepeatedStart, true);
        check(stop("b", Empty), MatchedStop, false);
        check(stop("b", Busy), RepeatedStop, false);
    }

    #[test]
    fn claude_clear_end_is_single_use_and_subordinate_to_typed_resets() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("old"));
        let now = std::time::Instant::now();
        let receipt = || {
            registry.sessions.lock().unwrap()["s"]
                .claude_clear_end
                .map(|end| end.at)
        };
        let end = |at| registry.observe_claude_clear_end("s", "gen", "old", at, None);
        assert!(end(now));
        assert!(end(now + std::time::Duration::from_secs(1)));
        assert_eq!(receipt(), Some(now));
        let next = now + std::time::Duration::from_secs(10);
        assert!(end(next));
        assert_eq!(receipt(), Some(next));
        let start = || registry.register_native_id("s", "claude-code", "gen", "new", true, None);
        assert_eq!(
            registry
                .observe_claude_clear_start("s", "gen", "new", None)
                .map(|pair| pair.root_matched),
            Some(false)
        );
        assert_eq!(start(), BindResult::Rejected);
        assert_eq!(receipt(), None);
        assert!(end(now));
        assert!(registry.reserve_reset("s", "claude-code", "/clear"));
        assert_eq!(receipt(), None);
        assert!(!end(now));
        assert_eq!(start(), BindResult::Held);
        registry.cancel_reset("s");
        assert_eq!(start(), BindResult::Rejected);
        assert!(end(now));
        registry.issue_with_native_id("s", "claude-code", "next", Some("old"));
        assert_eq!(receipt(), None);
        assert!(!end(now));
        assert_eq!(registry.epoch("s"), Some(0));
    }

    #[test]
    fn acknowledged_reset_without_candidate_commits_and_accepts_late_lifecycle_id() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));

        assert!(registry.acknowledge_reset("session").is_some());
        assert!(registry.complete_reset("session").is_some());
        assert_eq!(registry.epoch("session"), Some(1));
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "old", true, None,),
            BindResult::Rejected,
            "a delayed lifecycle event cannot restore the retired identity"
        );

        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None,),
            BindResult::Held,
            "the acknowledged reset must retain a slot for its matching lifecycle report"
        );
        assert!(registry.acknowledged_candidate_matches(
            "session",
            "claude-code",
            "generation",
            "new"
        ));
        assert!(registry.complete_reset("session").is_some());
        assert_eq!(registry.epoch("session"), Some(1));
        assert!(registry.native_id_matches("session", "claude-code", "generation", "new"));
    }

    #[test]
    fn candidate_free_reset_can_be_superseded_and_cancel_restores_reservation() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert!(registry.acknowledge_reset("session").is_some());
        assert!(registry.complete_reset("session").is_some());

        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        registry.cancel_reset("session");
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "old", true, None),
            BindResult::Rejected,
            "cancel restores the already-committed candidate-free reset"
        );
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None),
            BindResult::Held
        );
    }

    #[test]
    fn second_reset_reservation_cannot_restore_retired_id_or_bind_before_ack() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert!(registry.acknowledge_reset("session").is_some());
        assert!(registry.complete_reset("session").is_some());

        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert_eq!(
            registry
                .register_native_id("session", "claude-code", "generation", "old", false, None,),
            BindResult::Rejected,
            "ordinary registration cannot restore an identity retired by the first reset"
        );
        assert_eq!(
            registry.register_native_id(
                "session",
                "claude-code",
                "generation",
                "replacement",
                true,
                None,
            ),
            BindResult::Held,
            "a lifecycle candidate must stay held until the second reset is acknowledged"
        );
    }

    #[test]
    fn ordinary_registration_preserves_an_already_held_reset_candidate() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert!(registry.acknowledge_reset("session").is_some());
        assert!(registry.complete_reset("session").is_some());
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None),
            BindResult::Held
        );

        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", false, None),
            BindResult::Held,
            "the same held candidate may be re-reported without lifecycle fields"
        );
        assert_eq!(
            registry.register_native_id(
                "session",
                "claude-code",
                "generation",
                "other",
                false,
                None
            ),
            BindResult::Rejected
        );
    }

    #[test]
    fn revocation_invalidates_acknowledged_and_in_flight_reset_candidates() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None,),
            BindResult::Held
        );

        registry.revoke("session", "generation");

        assert!(registry.acknowledge_reset("session").is_none());
        assert!(registry.complete_reset("session").is_none());
        assert!(!registry.acknowledged_candidate_matches(
            "session",
            "claude-code",
            "generation",
            "new"
        ));
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None,),
            BindResult::Rejected
        );
    }

    #[test]
    fn committed_reset_retains_queued_prompt_until_persistence_is_confirmed() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert_eq!(
            registry.register_native_id("session", "claude-code", "generation", "new", true, None,),
            BindResult::Held
        );
        assert!(registry.acknowledge_reset("session").is_some());
        assert!(registry.queue_prompt_wait(
            "session",
            "claude-code",
            "generation",
            "new",
            "permission_prompt",
            None,
            1,
            0,
            None,
        ));

        let first = registry.complete_reset("session").unwrap();
        let retry = registry.complete_reset("session").unwrap();

        assert_eq!(first, retry);
        assert_eq!(
            retry.queued_prompt_wait.unwrap().notification_type,
            "permission_prompt"
        );
        assert!(registry.native_id_matches("session", "claude-code", "generation", "new"));
        assert!(registry.finish_queued_prompt_wait("session", 1));
        assert!(!registry.identity_reset_pending("session"));
    }

    #[test]
    fn finished_reset_retry_can_be_reclaimed_while_reset_remains_pending() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "claude-code", "/clear"));
        assert!(registry.acknowledge_reset("session").is_some());

        assert!(registry.schedule_reset_retry("session"));
        assert!(!registry.schedule_reset_retry("session"));
        assert!(registry.finish_reset_retry("session"));
        assert!(!registry.finish_reset_retry("session"));
        assert!(registry.schedule_reset_retry("session"));
    }

    #[test]
    fn late_candidate_without_queued_prompt_remains_retryable() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "copilot", "generation", Some("old"));
        assert!(registry.reserve_reset("session", "copilot", "/new"));
        assert!(registry.acknowledge_reset("session").is_some());
        assert_eq!(
            registry
                .complete_reset("session")
                .unwrap()
                .native_session_id,
            None
        );

        assert_eq!(
            registry.register_native_id(
                "session",
                "copilot",
                "generation",
                "replacement",
                true,
                Some(chrono::Utc::now() + chrono::Duration::seconds(1)),
            ),
            BindResult::Held
        );
        assert!(registry.reset_commit_pending("session"));
        assert!(registry.schedule_reset_retry("session"));
        assert!(!registry.schedule_reset_retry("session"));
        assert!(registry.finish_reset_retry("session"));
    }

    #[test]
    fn repeated_candidate_free_resets_keep_rollback_depth_bounded() {
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("session", "claude-code", "generation", Some("old"));

        for _ in 0..12 {
            assert!(registry.reserve_reset("session", "claude-code", "/clear"));
            assert!(registry.acknowledge_reset("session").is_some());
            assert_eq!(
                registry
                    .complete_reset("session")
                    .unwrap()
                    .native_session_id,
                None
            );

            let sessions = registry.sessions.lock().unwrap();
            let reset = sessions["session"].reset.as_ref().unwrap();
            let mut depth = 0;
            let mut previous = reset.superseded.as_deref();
            while let Some(snapshot) = previous {
                depth += 1;
                previous = snapshot.superseded.as_deref();
            }
            assert!(depth <= 1, "rollback chain grew to depth {depth}");
        }
    }

    #[test]
    fn queued_prompt_wait_detects_user_input_after_receipt() {
        let queued = super::QueuedPromptWait {
            notification_type: "permission_prompt".into(),
            prompt_kind: super::super::session_runtime::RuntimePromptKind::Permission,
            observed_at: None,
            receipt_sequence: 1,
            committed_input_sequence: 4,
            cwd: None,
        };
        assert!(!queued.superseded_by_committed_input(4, None));
        assert!(queued.superseded_by_committed_input(5, None));
        assert!(!queued.superseded_by_committed_input(5, Some(5)));
        assert!(queued.superseded_by_committed_input(6, Some(5)));
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn raw_authority_removal_cannot_cross_a_snapshot_callback() {
        let registry = Arc::new(PromptAuthorityRegistry::default());
        registry.issue("session", "claude-code", "generation");
        let (entered, ready) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let reader = registry.clone();
        let reader = std::thread::spawn(move || {
            reader.with_snapshot("session", |snapshot| {
                assert!(snapshot.is_some());
                entered.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(2)).unwrap();
            });
        });
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        let (started, beginning) = std::sync::mpsc::channel();
        let (removed, done) = std::sync::mpsc::channel();
        let writer = registry.clone();
        let writer = std::thread::spawn(move || {
            started.send(()).unwrap();
            writer.remove("session");
            removed.send(()).unwrap();
        });
        beginning.recv_timeout(Duration::from_secs(2)).unwrap();
        let crossed = done.recv_timeout(Duration::from_millis(50)).is_ok();
        release.send(()).unwrap();
        reader.join().unwrap();
        writer.join().unwrap();
        assert!(!crossed, "raw removal crossed the snapshot callback");
        registry.with_snapshot("session", |snapshot| assert!(snapshot.is_none()));
    }
    #[test]
    fn queued_claude_parallel_elicitations_preserve_ambiguity_after_reset() {
        use crate::runtime::session_runtime::{ClaudeElicitation, RuntimePromptKind};
        for (first, second) in [
            ("elicitation_dialog", "elicitation_dialog"),
            ("elicitation_dialog", "elicitation_url_dialog"),
            ("permission_prompt", "elicitation_dialog"),
            ("elicitation_dialog", "permission_prompt"),
        ] {
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "g", Some("old"));
            assert!(registry.reserve_reset("s", "claude-code", "/clear"));
            assert_eq!(
                registry.register_native_id("s", "claude-code", "g", "new", true, None),
                BindResult::Held
            );
            assert!(registry.queue_prompt_wait(
                "s",
                "claude-code",
                "g",
                "new",
                first,
                None,
                1,
                0,
                None
            ));
            assert!(registry.queue_prompt_wait(
                "s",
                "claude-code",
                "g",
                "new",
                second,
                None,
                2,
                0,
                None
            ));
            registry.acknowledge_reset("s").unwrap();
            let queued = registry
                .complete_reset("s")
                .unwrap()
                .queued_prompt_wait
                .unwrap();
            assert_eq!(
                queued.prompt_kind,
                RuntimePromptKind::ClaudeElicitation(ClaudeElicitation::Ambiguous),
                "{first}/{second}"
            );
        }
    }
    #[test]
    fn queued_claude_new_prompt_discards_only_superseded_ambiguity() {
        use crate::runtime::session_runtime::{ClaudeElicitation, RuntimePromptKind};
        for (input_sequence, reset_input_sequence, expected) in [
            (1, None, ClaudeElicitation::Dialog),
            (1, Some(1), ClaudeElicitation::Ambiguous),
            (2, Some(1), ClaudeElicitation::Dialog),
        ] {
            let registry = PromptAuthorityRegistry::default();
            registry.issue_with_native_id("s", "claude-code", "g", Some("old"));
            assert!(registry.reserve_reset("s", "claude-code", "/clear"));
            assert_eq!(
                registry.register_native_id("s", "claude-code", "g", "new", true, None),
                BindResult::Held
            );
            assert!(registry.queue_prompt_wait(
                "s",
                "claude-code",
                "g",
                "new",
                "elicitation_dialog",
                None,
                1,
                0,
                None
            ));
            if let Some(sequence) = reset_input_sequence {
                registry.note_reset_submission_input_sequence("s", sequence);
            }
            assert!(registry.queue_prompt_wait(
                "s",
                "claude-code",
                "g",
                "new",
                "elicitation_dialog",
                None,
                2,
                input_sequence,
                None
            ));
            registry.acknowledge_reset("s").unwrap();
            let queued = registry
                .complete_reset("s")
                .unwrap()
                .queued_prompt_wait
                .unwrap();
            assert_eq!(
                queued.prompt_kind,
                RuntimePromptKind::ClaudeElicitation(expected),
                "input={input_sequence}, reset={reset_input_sequence:?}"
            );
        }
    }
}
