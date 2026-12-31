//! Owns every write to `observed_status`/`attention` across the live session
//! handle and persisted metadata. See ADR 0027.

use crate::metadata::attention_mutations::{AttentionMutation, CommittedInputEvidence};
use crate::metadata::session_transactions::WriteScope;
use crate::metadata::{self, canonical_attention};
use crate::runtime::session_runtime::RuntimePromptKind;
use crate::session_types::SessionInfo;
use crate::session_view::{connectivity_for_status, terminal_outcome_for_status};
use crate::{AppState, SessionHandle};
use std::sync::Arc;

/// Non-serialized, per-owner write proof. Identical accepted writes revoke it.
#[derive(Debug)]
pub(crate) struct AttentionOwner {
    identity: std::sync::Arc<()>,
    revision: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct AttentionWriteToken {
    identity: std::sync::Arc<()>,
    revision: u64,
}

impl Default for AttentionOwner {
    fn default() -> Self {
        Self {
            identity: std::sync::Arc::new(()),
            revision: Some(0),
        }
    }
}

impl AttentionOwner {
    pub(crate) fn accepted_write(&mut self) -> Option<AttentionWriteToken> {
        self.revision = self.revision.and_then(|revision| revision.checked_add(1));
        self.revision.map(|revision| AttentionWriteToken {
            identity: self.identity.clone(),
            revision,
        })
    }

    pub(crate) fn snapshot(&self) -> Option<AttentionWriteToken> {
        self.revision.map(|revision| AttentionWriteToken {
            identity: self.identity.clone(),
            revision,
        })
    }

    pub(crate) fn owns(&self, token: &AttentionWriteToken) -> bool {
        std::sync::Arc::ptr_eq(&self.identity, &token.identity)
            && self.revision == Some(token.revision)
    }
}

/// Applies an externally-reported (or debug-injected) status observation to
/// the live session handle -- the in-memory mirror of what
/// `merge_agent_attention_signal_with_plan` just persisted. `attention` is
/// only derived while `info.lifecycle == "alive"`, matching the persisted
/// side's own gating; `summary` is only touched when a message is given.
pub(crate) fn apply_live_attention_fields(
    info: &mut SessionInfo,
    owner: &mut AttentionOwner,
    observed_status: &str,
    message: Option<&str>,
    source: &str,
    confidence: f64,
) {
    owner.accepted_write();
    info.observed_status = Some(observed_status.to_string());
    if info.lifecycle == "alive" {
        info.attention = canonical_attention(Some(observed_status));
    }
    info.attention_reason = None;
    if let Some(message) = message {
        info.summary = Some(message.to_string());
    }
    info.provenance.attention_source = Some(
        if source == "codex_hook" {
            "agent"
        } else {
            source
        }
        .to_string(),
    );
    info.provenance.attention_confidence = Some(confidence);
    info.provenance.attention_origin = Some(
        match source {
            "codex_hook" => "harness_hook",
            "agent" => "direct_agent",
            "user" => "user",
            "peon" => "peon",
            "process" => "process",
            "debug" => "debug",
            _ => "backend_inference",
        }
        .to_string(),
    );
    info.provenance.attention_updated_at = Some(crate::workspace_runtime::iso_now());
}

/// Applies a verified wait reason only when the session is live and currently in
/// `needs_you`; clears it otherwise so a prior wait's reason never lingers.
pub(crate) fn set_live_attention_reason(
    info: &mut SessionInfo,
    reason: Option<crate::session_types::AttentionReason>,
) {
    info.attention_reason =
        if info.lifecycle == "alive" && info.attention.as_deref() == Some("needs_you") {
            reason
        } else {
            None
        };
}

/// A transition the sidecar observes about itself, rather than a hook/debug
/// report of one.
#[derive(Clone, Copy)]
pub(crate) enum ProcessTransition {
    /// Committed terminal input implies the session is now working.
    CommittedWorking,
    /// The peon idle-timer sweep detected silence past the configured
    /// timeout.
    IdleTimeout,
}

pub(crate) struct ProcessTransitionFields {
    pub(crate) observed_status: &'static str,
    pub(crate) clear_question_fields: bool,
}

pub(crate) fn process_transition_fields(kind: ProcessTransition) -> ProcessTransitionFields {
    match kind {
        ProcessTransition::CommittedWorking => ProcessTransitionFields {
            observed_status: "working",
            clear_question_fields: true,
        },
        ProcessTransition::IdleTimeout => ProcessTransitionFields {
            observed_status: "idle",
            clear_question_fields: false,
        },
    }
}

pub(crate) fn apply_process_transition_to_handle(
    info: &mut SessionInfo,
    owner: &mut AttentionOwner,
    fields: &ProcessTransitionFields,
) {
    if info
        .provenance
        .attention_source
        .as_deref()
        .or(info.metadata_source.as_deref())
        == Some("user")
    {
        return;
    }
    owner.accepted_write();
    info.observed_status = Some(fields.observed_status.to_string());
    info.attention = Some(fields.observed_status.to_string());
    info.attention_reason = None;
    info.provenance.attention_source = Some("process".into());
    info.provenance.attention_confidence = Some(1.0);
    info.provenance.attention_origin = Some("process".into());
    info.provenance.attention_updated_at = Some(crate::workspace_runtime::iso_now());
    if fields.clear_question_fields {
        info.needs_user_input = None;
        info.detected_question = None;
        info.suggested_options = None;
    }
}

pub(crate) fn apply_process_transition_to_meta(
    meta: &mut metadata::SessionMetadata,
    fields: &ProcessTransitionFields,
) {
    meta.observed_status = Some(fields.observed_status.to_string());
    meta.attention = Some(fields.observed_status.to_string());
    meta.provenance.attention_source = Some("process".into());
    meta.provenance.attention_confidence = Some(1.0);
    meta.provenance.attention_origin = Some("process".into());
    if fields.clear_question_fields {
        meta.needs_user_input = None;
        meta.detected_question = None;
        meta.suggested_options = None;
    }
}

/// How a committed-metadata mirror updates `handle.runtime.active_prompt_kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptKindSync {
    Preserve,
    Set(Option<RuntimePromptKind>),
}

/// How a committed-metadata mirror updates `handle.info.provenance`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProvenanceSync {
    /// Replace the entire provenance struct from committed metadata.
    Full,
    /// Replace only the attention provenance fields, preserving work/summary provenance.
    AttentionOnly,
}

/// Canonical policy describing how one committed `SessionMetadata` record is
/// mirrored onto the live `SessionHandle` and its runtime invalidation state.
/// Construct via the named policy methods below so invalidation invariants
/// cannot be bypassed ad hoc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AttentionMirrorOptions {
    record_accepted_write: bool,
    clear_question_fields: bool,
    provenance: ProvenanceSync,
    sync_metadata_source: bool,
    invalidate_native_approval: bool,
    clear_pending_work_signal: bool,
    prompt_kind: PromptKindSync,
    attention_reason: Option<crate::session_types::AttentionReason>,
}

impl AttentionMirrorOptions {
    /// Mirrors a committed Peon inference write (JSON or SQL path).
    pub(crate) const fn peon(attention_written: bool) -> Self {
        Self {
            record_accepted_write: attention_written,
            clear_question_fields: false,
            provenance: ProvenanceSync::Full,
            sync_metadata_source: true,
            invalidate_native_approval: false,
            clear_pending_work_signal: false,
            prompt_kind: PromptKindSync::Preserve,
            attention_reason: None,
        }
    }

    /// Mirrors an authenticated agent metadata patch carrying `WriteScope::ATTENTION`.
    pub(crate) const fn agent_patch() -> Self {
        Self {
            record_accepted_write: true,
            clear_question_fields: false,
            provenance: ProvenanceSync::AttentionOnly,
            sync_metadata_source: false,
            invalidate_native_approval: true,
            clear_pending_work_signal: true,
            prompt_kind: PromptKindSync::Set(None),
            attention_reason: None,
        }
    }

    /// Mirrors a committed prompt-authority record (Claude/Copilot prompt wait or clear).
    pub(crate) fn prompt_commit(next_kind: Option<RuntimePromptKind>) -> Self {
        Self {
            record_accepted_write: true,
            clear_question_fields: true,
            provenance: ProvenanceSync::AttentionOnly,
            sync_metadata_source: false,
            invalidate_native_approval: false,
            clear_pending_work_signal: false,
            prompt_kind: PromptKindSync::Set(next_kind),
            attention_reason: next_kind.and_then(RuntimePromptKind::attention_reason),
        }
    }

    /// Mirrors a committed Codex hook attention transition (JSON or SQL path).
    /// The Codex approval application owns the native-approval tracker directly.
    pub(crate) const fn codex_hook_transition() -> Self {
        Self {
            record_accepted_write: true,
            clear_question_fields: true,
            provenance: ProvenanceSync::Full,
            sync_metadata_source: false,
            invalidate_native_approval: false,
            clear_pending_work_signal: true,
            prompt_kind: PromptKindSync::Preserve,
            attention_reason: None,
        }
    }

    /// Mirrors a committed native terminal-status (OSC) transition.
    pub(crate) const fn native_terminal_status(
        attention_reason: Option<crate::session_types::AttentionReason>,
    ) -> Self {
        Self {
            record_accepted_write: true,
            clear_question_fields: false,
            provenance: ProvenanceSync::Full,
            sync_metadata_source: false,
            invalidate_native_approval: false,
            clear_pending_work_signal: true,
            prompt_kind: PromptKindSync::Preserve,
            attention_reason,
        }
    }

    /// Mirrors a committed desktop-authorized user attention override or
    /// restoration to automatic observation.
    pub(crate) const fn user_override() -> Self {
        Self {
            record_accepted_write: true,
            clear_question_fields: true,
            provenance: ProvenanceSync::AttentionOnly,
            sync_metadata_source: false,
            invalidate_native_approval: true,
            clear_pending_work_signal: true,
            prompt_kind: PromptKindSync::Set(None),
            attention_reason: None,
        }
    }
}

fn sync_interactive_activity_from_metadata(
    handle: &mut SessionHandle,
    stored: &metadata::SessionMetadata,
) {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&stored.last_activity) {
        let at = parsed.with_timezone(&chrono::Utc);
        if at > handle.runtime.last_interactive_at {
            handle.runtime.record_interactive_activity(at);
        }
    }
    if stored.observed_status.as_deref() == Some("working") {
        handle.runtime.clear_auto_archive_warning();
    }
}

/// Canonical committed-metadata-to-`SessionHandle` attention mirror.
/// Enforces `attention_owner.accepted_write()`, `native_approval.invalidate()`,
/// `pending_work_signal`, `active_prompt_kind`, question fields, and provenance
/// synchronization according to `options`.
pub(crate) fn mirror_committed_attention(
    handle: &mut SessionHandle,
    stored: &metadata::SessionMetadata,
    options: AttentionMirrorOptions,
) {
    if options.record_accepted_write {
        handle.runtime.attention_owner.accepted_write();
    }
    let attention_provenance_changed = stored.provenance.attention_updated_at
        != handle.info.provenance.attention_updated_at
        || stored.provenance.attention_source != handle.info.provenance.attention_source
        || stored.provenance.attention_origin != handle.info.provenance.attention_origin;
    if attention_provenance_changed || stored.attention.as_deref() != Some("idle") {
        handle.runtime.next_prompt.clear();
    }
    handle.info.observed_status = stored.observed_status.clone();
    handle.info.attention = stored.attention.clone();
    if options.record_accepted_write {
        set_live_attention_reason(&mut handle.info, options.attention_reason);
    } else if attention_provenance_changed
        || handle.info.lifecycle != "alive"
        || handle.info.attention.as_deref() != Some("needs_you")
    {
        handle.info.attention_reason = None;
    }
    if options.clear_question_fields {
        handle.info.needs_user_input = None;
        handle.info.detected_question = None;
        handle.info.suggested_options = None;
    } else {
        handle.info.needs_user_input = stored.needs_user_input;
        handle.info.detected_question = stored.detected_question.clone();
        handle.info.suggested_options = stored.suggested_options.clone();
    }
    match options.provenance {
        ProvenanceSync::Full => {
            handle.info.summary.clone_from(&stored.summary);
            handle.info.provenance = stored.provenance.clone();
        }
        ProvenanceSync::AttentionOnly => {
            handle.info.provenance.attention_source = stored.provenance.attention_source.clone();
            handle.info.provenance.attention_confidence = stored.provenance.attention_confidence;
            handle.info.provenance.attention_origin = stored.provenance.attention_origin.clone();
            handle.info.provenance.attention_updated_at =
                stored.provenance.attention_updated_at.clone();
        }
    }
    if options.sync_metadata_source {
        handle.info.metadata_source = Some(stored.metadata_source.clone());
        handle.info.metadata_confidence = Some(stored.metadata_confidence);
    }
    if options.invalidate_native_approval {
        if let Some(tracker) = handle.runtime.native_approval.as_mut() {
            tracker.invalidate();
        }
    }
    if options.clear_pending_work_signal {
        handle.pending_work_signal = None;
    }
    match options.prompt_kind {
        PromptKindSync::Preserve => {}
        PromptKindSync::Set(next_kind) => {
            handle.runtime.active_prompt_kind = next_kind;
        }
    }
    sync_interactive_activity_from_metadata(handle, stored);
}

/// Mirrors a committed authenticated agent metadata patch onto the live
/// `SessionHandle`, routing attention-scope updates through
/// [`mirror_committed_attention`].
pub(crate) fn mirror_agent_metadata_patch(
    handle: &mut SessionHandle,
    stored: &metadata::SessionMetadata,
    scope: WriteScope,
    updates_summary: bool,
) {
    handle.info.last_activity_at = Some(stored.last_activity.clone());
    handle.info.worktree_binding = stored.worktree_binding.clone();
    if scope.attention {
        mirror_committed_attention(handle, stored, AttentionMirrorOptions::agent_patch());
    } else {
        sync_interactive_activity_from_metadata(handle, stored);
    }
    if scope.work {
        handle.info.work_phase = stored.work_phase.clone();
        handle.info.next_action = stored.next_action.clone();
        handle.info.blocker_description = stored.blocker_description.clone();
        handle.info.failed_command = stored.failed_command.clone();
        handle.info.failed_test = stored.failed_test.clone();
        handle.info.metadata_source = Some(stored.metadata_source.clone());
        handle.info.metadata_confidence = Some(stored.metadata_confidence);
        handle.info.provenance.work_metadata_updated_at =
            stored.provenance.work_metadata_updated_at.clone();
    }
    if updates_summary {
        mirror_current_summary(&mut handle.info, stored);
    }
}

pub(crate) fn mirror_current_summary(info: &mut SessionInfo, stored: &metadata::SessionMetadata) {
    info.summary = stored.summary.clone();
    info.provenance.summary_source = stored.provenance.summary_source.clone();
    info.provenance.summary_confidence = stored.provenance.summary_confidence;
    info.provenance.summary_observed_at = stored.provenance.summary_observed_at.clone();
}

/// Clears the live attention tuple and active prompt kind after prompt-authority
/// reset or revocation, optionally mirroring updated provenance from disk.
pub(crate) fn clear_live_attention_tuple(
    handle: &mut SessionHandle,
    provenance: Option<metadata::MetadataProvenance>,
) {
    handle.runtime.attention_owner.accepted_write();
    handle.info.observed_status = None;
    handle.info.attention = None;
    handle.info.attention_reason = None;
    handle.info.needs_user_input = None;
    handle.info.detected_question = None;
    handle.info.suggested_options = None;
    if let Some(provenance) = provenance {
        handle.info.provenance = provenance;
    }
    handle.runtime.active_prompt_kind = None;
}

/// Mirrors a committed lifecycle record (e.g. SQL lifecycle publication) onto
/// the live `SessionHandle`.
pub(crate) fn mirror_committed_lifecycle(
    handle: &mut SessionHandle,
    stored: &metadata::SessionMetadata,
    attention_written: bool,
) {
    if attention_written {
        handle.runtime.attention_owner.accepted_write();
    }
    let attention_provenance_changed = stored.provenance.attention_updated_at
        != handle.info.provenance.attention_updated_at
        || stored.provenance.attention_source != handle.info.provenance.attention_source
        || stored.provenance.attention_origin != handle.info.provenance.attention_origin;
    handle.info.status = stored.status.clone();
    handle.info.lifecycle_phase = stored.lifecycle_phase.clone();
    handle.info.lifecycle = stored.lifecycle.clone();
    handle.info.attention = stored.attention.clone();
    if attention_written
        || attention_provenance_changed
        || handle.info.lifecycle != "alive"
        || handle.info.attention.as_deref() != Some("needs_you")
    {
        handle.info.attention_reason = None;
    }
    handle.info.connectivity = Some(stored.connectivity.clone());
    handle.info.terminal_outcome = stored.terminal_outcome.clone();
    handle.info.observed_status = stored.observed_status.clone();
    handle.info.final_observed_status = stored
        .final_observed_status_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.value.clone());
    handle.info.last_activity_at = Some(stored.last_activity.clone());
    handle.info.provenance = stored.provenance.clone();
    if handle.info.lifecycle_phase == "ended" {
        handle.resume_in_progress = false;
    }
    if handle.info.lifecycle != "alive" || handle.info.lifecycle_phase != "active" {
        handle.runtime.clear_auto_archive_warning();
    } else {
        sync_interactive_activity_from_metadata(handle, stored);
    }
}

/// Mirrors a finalized ended lifecycle transition onto the live `SessionHandle`.
pub(crate) fn mirror_ended_lifecycle(
    handle: &mut SessionHandle,
    final_status: &str,
    final_observed_status: Option<String>,
    now: String,
) {
    handle.runtime.attention_owner.accepted_write();
    handle.info.status = final_status.to_string();
    handle.info.lifecycle_phase = "ended".into();
    handle.info.lifecycle = "dead".into();
    handle.info.attention = None;
    handle.info.attention_reason = None;
    handle.info.connectivity = Some(connectivity_for_status(final_status).into());
    handle.info.terminal_outcome = terminal_outcome_for_status(final_status);
    handle.info.observed_status = None;
    handle.info.final_observed_status = final_observed_status;
    handle.info.last_activity_at = Some(now);
    handle.resume_in_progress = false;
    handle.runtime.clear_auto_archive_warning();
}

/// Marks a live `SessionHandle` as entering the `ending` lifecycle phase.
pub(crate) fn mark_handle_ending(handle: &mut SessionHandle, now: String) {
    handle.runtime.attention_owner.accepted_write();
    handle.info.status = "running".into();
    handle.info.lifecycle_phase = "ending".into();
    handle.info.lifecycle = "stopping".into();
    handle.info.attention = None;
    handle.info.attention_reason = None;
    handle.info.connectivity = Some(connectivity_for_status("running").into());
    handle.info.terminal_outcome = None;
    handle.info.observed_status = None;
    handle.info.last_activity_at = Some(now);
    handle.runtime.clear_auto_archive_warning();
}

/// Refreshes an already-ending `SessionHandle` on a subsequent terminal
/// status signal without re-entering ending or restoring live attention.
pub(crate) fn refresh_ending_handle(handle: &mut SessionHandle, now: String) {
    handle.runtime.attention_owner.accepted_write();
    handle.info.last_activity_at = Some(now);
    handle.info.observed_status = None;
    handle.runtime.clear_auto_archive_warning();
}

/// Terminal input characteristics used by [`mark_committed_input_working`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct CommittedInput {
    pub(crate) output_boundary: Option<u64>,
    pub(crate) line_completed: bool,
    pub(crate) printable_keystroke: bool,
    pub(crate) mouse_button_event: bool,
}

struct CommittedInputDecision {
    already_working: bool,
    codex_permission_owned: bool,
    harness_permission_owned: bool,
    is_elicitation: bool,
    committed_input: bool,
    commit_working: bool,
}

fn owns_codex_permission_prompt(handle: &SessionHandle) -> bool {
    handle
        .runtime
        .native_approval
        .as_ref()
        .is_some_and(|tracker| {
            tracker.protects_permission_wait(&handle.runtime.attention_owner, &handle.info)
        })
}

pub(crate) fn can_clear_input_summary(handle: &SessionHandle) -> bool {
    handle.info.lifecycle == "alive"
        && handle.info.lifecycle_phase == "active"
        && handle.info.attention_reason != Some(crate::session_types::AttentionReason::Approval)
        && handle.runtime.active_prompt_kind != Some(RuntimePromptKind::Permission)
        && !owns_codex_permission_prompt(handle)
}

fn evaluate_committed_input(
    handle: &SessionHandle,
    id: &str,
    input: CommittedInput,
) -> CommittedInputDecision {
    let already_working = handle.info.observed_status.as_deref() == Some("working")
        && handle.info.attention.as_deref() == Some("working")
        && handle.info.provenance.attention_source.as_deref() == Some("process")
        && handle.info.provenance.attention_confidence == Some(1.0)
        && handle.info.needs_user_input.is_none()
        && handle.info.detected_question.is_none()
        && handle.info.suggested_options.is_none()
        && handle.pending_work_signal.is_none();
    // A hook-reported prompt normally defers to the hook for the working
    // transition. A validated permission prompt can be answered with one key.
    let codex_permission_owned = owns_codex_permission_prompt(handle);
    let validated_harness_prompt = matches!(
        handle
            .info
            .harness_id
            .as_deref()
            .or(handle.info.harness.as_deref()),
        Some("claude-code" | "copilot")
    ) && crate::runtime::prompt_authority::registry().is_active(id);
    let harness_permission_owned = matches!(
        handle.runtime.active_prompt_kind,
        Some(RuntimePromptKind::Permission)
    ) && validated_harness_prompt;
    let is_elicitation = handle
        .runtime
        .active_prompt_kind
        .is_some_and(RuntimePromptKind::is_elicitation);
    let permission_owned = codex_permission_owned || harness_permission_owned;
    let attention_source = handle
        .info
        .provenance
        .attention_source
        .as_deref()
        .or(handle.info.metadata_source.as_deref());
    let single_key_policy = match handle.runtime.active_prompt_kind {
        Some(RuntimePromptKind::Permission) => permission_owned,
        Some(_) => false,
        None => {
            permission_owned
                || matches!(
                    (handle.active_work_hook, attention_source),
                    (false, Some("agent" | "process"))
                )
        }
    };
    let single_key_qualifies = input.printable_keystroke
        && handle.info.attention.as_deref() == Some("needs_you")
        && single_key_policy;
    let codex_mouse_click_qualifies = input.mouse_button_event
        && handle.active_work_hook
        && handle.info.attention.as_deref() == Some("needs_you")
        && permission_owned;
    let committed_input =
        input.line_completed || single_key_qualifies || codex_mouse_click_qualifies;
    // A newline can be an empty Return. Count it for ordering but wait for
    // Claude to accept the turn unless this input answers a protected request.
    let commit_working = (!handle.runtime.claude_native
        || harness_permission_owned
        || (is_elicitation && validated_harness_prompt))
        && !handle.runtime.terminal_status_active
        && !already_working
        && committed_input
        && attention_source != Some("user")
        && (!is_elicitation || (input.line_completed && validated_harness_prompt))
        && (!handle.active_work_hook
            || permission_owned
            || (input.line_completed
                && (matches!(
                    attention_source,
                    None | Some("unknown" | "debug" | "backend_inference" | "process" | "peon")
                ) || (is_elicitation && validated_harness_prompt))));
    CommittedInputDecision {
        already_working,
        codex_permission_owned,
        harness_permission_owned,
        is_elicitation,
        committed_input,
        commit_working,
    }
}

fn committed_input_evidence(
    handle: &SessionHandle,
    decision: &CommittedInputDecision,
) -> CommittedInputEvidence {
    CommittedInputEvidence {
        codex_permission_owned: decision.codex_permission_owned,
        harness_permission_owned: decision.harness_permission_owned,
        is_elicitation: decision.is_elicitation,
        active_work_hook: handle.active_work_hook,
        observed_status: handle.info.observed_status.clone(),
        attention: handle.info.attention.clone(),
    }
}

/// The SQL side of a delivered input, with what was true when it arrived.
fn committed_input_step(
    handle: &mut SessionHandle,
    id: &str,
    input: CommittedInput,
    accepted_at: chrono::DateTime<chrono::Utc>,
    generation: u64,
    approval: Option<Option<u64>>,
) -> crate::session_application::sql_writes::live_write::Step<()> {
    use crate::session_application::sql_writes::live_write::{Step, Write};
    let decision = evaluate_committed_input(handle, id, input);
    if input.line_completed && !can_clear_input_summary(handle) {
        handle.runtime.summary_kept_by_input = Some(generation);
    }
    if decision.committed_input {
        // Input that did not look like an answer on arrival still ends older
        // prompts. Its sequence stays as it was: counting it now would place it
        // after prompts that were queued later.
        handle.runtime.committed_input_at =
            handle.runtime.committed_input_at.max(Some(accepted_at));
        handle.runtime.answered_in_lane_at =
            handle.runtime.answered_in_lane_at.max(Some(accepted_at));
    }
    if !decision.commit_working {
        if decision.committed_input {
            handle.runtime.active_prompt_kind = None;
        }
        return Step::Done(());
    }
    let evidence = committed_input_evidence(handle, &decision);
    let id = id.to_owned();
    Step::Write(Write {
        intent: metadata::internal_mutations::InternalMutation::Attention(
            AttentionMutation::CommittedInput(evidence),
        ),
        admitted: None,
        recheck: Box::new(move |view| {
            evaluate_committed_input(view.handle, &id, input)
                .commit_working
                .then_some(())
                .ok_or(())
        }),
        publish: Box::new(move |view, stored, _| {
            if stored.is_some() {
                apply_process_transition_to_handle(
                    &mut view.handle.info,
                    &mut view.handle.runtime.attention_owner,
                    &process_transition_fields(ProcessTransition::CommittedWorking),
                );
                view.handle.pending_work_signal = None;
                // An approval reported since this input was accepted stays.
                let tracker = view.handle.runtime.native_approval.as_mut();
                if let Some(tracker) =
                    tracker.filter(|tracker| Some(tracker.hook_revision()) == approval)
                {
                    tracker.invalidate();
                }
                view.handle.runtime.active_prompt_kind = None;
            }
        }),
        afterwards: None,
    })
}

/// A key that answered the shown prompt still ends older prompts when the store
/// could not take its write.
fn keep_answer_fence(
    state: Arc<AppState>,
    id: String,
    runtime: crate::runtime::session_runtime::RuntimeIdentity,
    accepted_at: chrono::DateTime<chrono::Utc>,
    ticket: crate::session_application::sql_writes::live_write::Ticket<()>,
) {
    use crate::session_application::sql_writes::live_write::WriteFailure;
    let Ok(tasks) = tokio::runtime::Handle::try_current() else {
        return;
    };
    tasks.spawn(async move {
        if !matches!(ticket.finish().await, Err(WriteFailure::Store(_))) {
            return;
        }
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(&id);
        if let Some(handle) = handle.filter(|handle| handle.runtime.identity() == runtime) {
            handle.runtime.committed_input_at =
                handle.runtime.committed_input_at.max(Some(accepted_at));
            handle.runtime.answered_in_lane_at =
                handle.runtime.answered_in_lane_at.max(Some(accepted_at));
        }
    });
}

fn finish_input_fences(
    handle: &mut SessionHandle,
    next_generation: u64,
    accepted_at: chrono::DateTime<chrono::Utc>,
    mark_committed: bool,
) {
    handle.runtime.input_generation = next_generation;
    handle.runtime.accepted_input_at = Some(accepted_at);
    if mark_committed {
        handle.runtime.committed_input_at = Some(accepted_at);
        handle.runtime.active_prompt_kind = None;
    }
}

fn record_peon_output_touch(state: &Arc<AppState>, id: &str) {
    state
        .peon
        .last_output
        .write()
        .unwrap()
        .insert(id.to_string(), tokio::time::Instant::now());
}

fn apply_committed_working_to_handle(handle: &mut SessionHandle, fields: &ProcessTransitionFields) {
    apply_process_transition_to_handle(
        &mut handle.info,
        &mut handle.runtime.attention_owner,
        fields,
    );
    if let Some(tracker) = handle.runtime.native_approval.as_mut() {
        tracker.invalidate();
    }
    handle.pending_work_signal = None;
}

#[derive(Default)]
pub(crate) struct CommittedInputOutcome {
    pub(crate) can_clear_summary: bool,
    // True only for a completed line with pre-effect process-owned Working and no prompt/terminal authority.
    pub(crate) plain_working: bool,
}

#[cfg(test)]
pub(crate) fn mark_committed_input_working(
    state: &Arc<AppState>,
    id: &str,
    input: CommittedInput,
) -> bool {
    mark_committed_input_working_with_outcome(state, id, input).can_clear_summary
}

#[cfg(test)]
pub(crate) fn mark_committed_input_working_with_outcome(
    state: &Arc<AppState>,
    id: &str,
    input: CommittedInput,
) -> CommittedInputOutcome {
    mark_committed_terminal_frame(state, id, input, false)
}

/// Atomically advances terminal input fences and, when the input qualifies as
/// committed working activity, persists and mirrors `ProcessTransition::CommittedWorking`
/// under the documented `workspace -> sessions` lock order (ADR 0027).
///
/// Caller contract (not enforced here): call only for a non-empty frame whose
/// delivery to the PTY was accepted. `line_completed` is whether this frame
/// finished a submitted line (`\r`/`\n` outside bracketed paste);
/// `printable_keystroke` is whether the frame appended a printable character
/// (`buf_grew`), gating the narrow single-key direct-commit path for
/// hook-sourced `needs_you` prompts without waiting on PTY output redraws.
/// Every accepted frame advances the native input generation. Focus reports
/// leave Peon's queued output and quiet period intact. Returns whether
/// the submitted line may clear the summary, using prompt ownership before
/// this frame can acknowledge and remove it.
pub(crate) fn mark_committed_terminal_frame(
    state: &Arc<AppState>,
    id: &str,
    input: CommittedInput,
    focus_report: bool,
) -> CommittedInputOutcome {
    let ws_guard = state.workspace.lock().unwrap();
    let mut sessions = state.sessions.lock().unwrap();
    let Some(handle) = sessions.get_mut(id) else {
        return CommittedInputOutcome::default();
    };
    if handle.info.lifecycle != "alive" {
        return CommittedInputOutcome::default();
    }
    let decision = evaluate_committed_input(handle, id, input);
    let Some(next_generation) = handle.runtime.input_generation.checked_add(1) else {
        tracing::warn!("input generation overflow");
        return CommittedInputOutcome::default();
    };
    let can_clear_summary = input.line_completed && can_clear_input_summary(handle);
    let plain_working = decision.already_working
        && can_clear_summary
        && handle.runtime.active_prompt_kind.is_none()
        && !handle.runtime.terminal_status_active;
    let accepted_at = chrono::Utc::now();
    let cleared_auto_archive_warning = handle.runtime.record_interactive_activity(accepted_at);
    if focus_report {
        finish_input_fences(handle, next_generation, accepted_at, false);
        drop(sessions);
        drop(ws_guard);
        if cleared_auto_archive_warning {
            state.updates.sessions_changed();
        }
        return CommittedInputOutcome::default();
    }
    handle.runtime.next_prompt.input(accepted_at);
    handle.runtime.min_peon_output_revision = input
        .output_boundary
        .unwrap_or(handle.runtime.peon_output_revision);
    let sql = ws_guard.as_ref().and_then(|ws| {
        crate::session_application::sql_writes::SessionWrites::for_workspace(state, ws)
    });
    let writing = sql.as_ref().is_some_and(|writes| writes.is_writing(id));
    // While a write waits, the shown prompt may already be answered, so whether
    // a single key answers one is decided in the lane.
    if decision.committed_input && (input.line_completed || !writing) {
        // The PTY accepted this input before this function was called. Advance
        // both in-memory ordering fences before metadata I/O, so a queued or
        // timestamped pre-input prompt cannot be replayed if persistence fails.
        handle.runtime.committed_input_sequence =
            handle.runtime.committed_input_sequence.saturating_add(1);
        handle.runtime.committed_input_at = Some(accepted_at);
    }
    if let Some(writes) = sql {
        // An earlier write may still be waiting to show a prompt this input has
        // answered, so anything it could change is decided in the lane.
        let may_answer =
            input.printable_keystroke || (input.mouse_button_event && handle.active_work_hook);
        let undecided = decision.commit_working
            || (writing && (decision.committed_input || (may_answer && writes.has_spare_places())));
        finish_input_fences(
            handle,
            next_generation,
            accepted_at,
            decision.committed_input && !undecided,
        );
        let runtime = handle.runtime.identity();
        let approval = handle
            .runtime
            .native_approval
            .as_ref()
            .map(|tracker| tracker.hook_revision());
        if undecided {
            // Joins the lane before releasing the session, so a prompt that
            // opens next cannot get ahead and look answered by this input.
            let session = id.to_owned();
            let ticket = writes.submit(id, runtime.clone(), move |view| {
                committed_input_step(
                    view.handle,
                    &session,
                    input,
                    accepted_at,
                    next_generation,
                    approval,
                )
            });
            if decision.committed_input && !input.line_completed && writing {
                keep_answer_fence(state.clone(), id.to_owned(), runtime, accepted_at, ticket);
            } else {
                ticket.detach();
            }
        } else if input.line_completed && !can_clear_summary {
            handle.runtime.summary_kept_by_input = Some(next_generation);
        }
        drop(sessions);
        drop(ws_guard);
        if cleared_auto_archive_warning {
            state.updates.sessions_changed();
        }
        record_peon_output_touch(state, id);
        // An answer still being saved may leave its prompt showing, so whether
        // this line clears the summary is decided in the lane.
        return CommittedInputOutcome {
            can_clear_summary: input.line_completed,
            plain_working,
        };
    }
    if !decision.commit_working {
        finish_input_fences(
            handle,
            next_generation,
            accepted_at,
            decision.committed_input,
        );
        drop(sessions);
        drop(ws_guard);
        if cleared_auto_archive_warning {
            state.updates.sessions_changed();
        }
        record_peon_output_touch(state, id);
        return CommittedInputOutcome {
            can_clear_summary,
            plain_working,
        };
    }
    let fields = process_transition_fields(ProcessTransition::CommittedWorking);
    if ws_guard.is_none() {
        // A detached test/runtime has no metadata store, so there is no
        // durable state to diverge from. Apply the exact same live-handle
        // transition and invalidation invariants as the workspace-backed path
        // (including `native_approval.invalidate()` per ADR 0027).
        apply_committed_working_to_handle(handle, &fields);
        finish_input_fences(handle, next_generation, accepted_at, true);
        drop(sessions);
        drop(ws_guard);
        if cleared_auto_archive_warning {
            state.updates.sessions_changed();
        }
        record_peon_output_touch(state, id);
        return CommittedInputOutcome {
            can_clear_summary,
            plain_working: false,
        };
    }
    let ws = ws_guard.as_ref().expect("workspace checked above");
    let evidence = committed_input_evidence(handle, &decision);
    let persisted = ws
        .metadata
        .apply_attention(id, || AttentionMutation::CommittedInput(evidence))
        .map(|(saved, _)| saved);
    let attention_committed = match persisted {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(_) => {
            tracing::warn!("failed to persist input attention transition");
            false
        }
    };
    if !attention_committed {
        finish_input_fences(handle, next_generation, accepted_at, false);
        drop(sessions);
        drop(ws_guard);
        if cleared_auto_archive_warning {
            state.updates.sessions_changed();
        }
        record_peon_output_touch(state, id);
        return CommittedInputOutcome {
            can_clear_summary,
            plain_working: false,
        };
    }
    apply_committed_working_to_handle(handle, &fields);
    finish_input_fences(handle, next_generation, accepted_at, true);
    drop(sessions);
    drop(ws_guard);
    if cleared_auto_archive_warning {
        state.updates.sessions_changed();
    }
    record_peon_output_touch(state, id);
    CommittedInputOutcome {
        can_clear_summary,
        plain_working: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare_info(lifecycle: &str) -> SessionInfo {
        let mut info = crate::test_support::test_session_info(
            "s1",
            "Session",
            "/workspace/s1",
            "running",
            "now",
        );
        info.lifecycle = lifecycle.to_string();
        info
    }

    #[test]
    fn identical_accepted_write_revokes_opaque_ownership() {
        let mut owner = AttentionOwner::default();
        let first = owner.accepted_write().unwrap();
        owner.accepted_write();
        assert!(!owner.owns(&first));
        let replacement = AttentionOwner::default();
        assert!(!replacement.owns(&first));
    }

    #[test]
    fn attention_revision_exhaustion_never_reuses_a_token() {
        let mut owner = AttentionOwner::default();
        owner.revision = Some(u64::MAX - 1);
        let last = owner.accepted_write().unwrap();
        assert!(owner.owns(&last));
        assert!(owner.accepted_write().is_none());
        assert!(!owner.owns(&last));
        assert!(owner.accepted_write().is_none());
    }

    #[test]
    fn apply_live_attention_fields_sets_status_and_derives_attention_when_alive() {
        let mut info = bare_info("alive");
        apply_live_attention_fields(
            &mut info,
            &mut AttentionOwner::default(),
            "waiting_for_input",
            Some("hi"),
            "agent",
            1.0,
        );
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.summary.as_deref(), Some("hi"));
        assert_eq!(info.provenance.attention_source.as_deref(), Some("agent"));
        assert_eq!(info.provenance.attention_confidence, Some(1.0));
    }

    #[test]
    fn apply_live_attention_fields_leaves_attention_untouched_when_not_alive() {
        let mut info = bare_info("dead");
        info.attention = Some("idle".to_string());
        apply_live_attention_fields(
            &mut info,
            &mut AttentionOwner::default(),
            "working",
            None,
            "process",
            1.0,
        );
        assert_eq!(info.observed_status.as_deref(), Some("working"));
        assert_eq!(info.attention.as_deref(), Some("idle"));
    }

    #[test]
    fn apply_live_attention_fields_leaves_summary_untouched_when_no_message() {
        let mut info = bare_info("alive");
        info.summary = Some("previous".to_string());
        apply_live_attention_fields(
            &mut info,
            &mut AttentionOwner::default(),
            "working",
            None,
            "process",
            1.0,
        );
        assert_eq!(info.summary.as_deref(), Some("previous"));
    }

    #[test]
    fn process_transition_fields_for_committed_working() {
        let fields = process_transition_fields(ProcessTransition::CommittedWorking);
        assert_eq!(fields.observed_status, "working");
        assert!(fields.clear_question_fields);
    }

    #[test]
    fn process_transition_fields_for_idle_timeout() {
        let fields = process_transition_fields(ProcessTransition::IdleTimeout);
        assert_eq!(fields.observed_status, "idle");
        assert!(!fields.clear_question_fields);
    }

    #[test]
    fn apply_process_transition_to_handle_clears_question_fields_when_flagged() {
        let mut info = bare_info("alive");
        info.needs_user_input = Some(true);
        info.detected_question = Some("what next?".to_string());
        info.suggested_options = Some(vec!["a".to_string()]);
        let fields = process_transition_fields(ProcessTransition::CommittedWorking);
        apply_process_transition_to_handle(&mut info, &mut AttentionOwner::default(), &fields);
        assert_eq!(info.observed_status.as_deref(), Some("working"));
        assert_eq!(info.attention.as_deref(), Some("working"));
        assert_eq!(info.provenance.attention_source.as_deref(), Some("process"));
        assert_eq!(info.provenance.attention_confidence, Some(1.0));
        assert_eq!(info.needs_user_input, None);
        assert_eq!(info.detected_question, None);
        assert_eq!(info.suggested_options, None);
    }

    #[test]
    fn apply_process_transition_to_handle_preserves_question_fields_when_not_flagged() {
        let mut info = bare_info("alive");
        info.needs_user_input = Some(true);
        info.detected_question = Some("what next?".to_string());
        let fields = process_transition_fields(ProcessTransition::IdleTimeout);
        apply_process_transition_to_handle(&mut info, &mut AttentionOwner::default(), &fields);
        assert_eq!(info.observed_status.as_deref(), Some("idle"));
        assert_eq!(info.needs_user_input, Some(true));
        assert_eq!(info.detected_question.as_deref(), Some("what next?"));
    }

    #[test]
    fn apply_process_transition_to_meta_mirrors_handle_behavior() {
        let mut meta = crate::test_support::test_session_metadata(
            "s1",
            "Session",
            "/workspace/s1",
            "running",
            "now",
            "now",
        );
        meta.needs_user_input = Some(true);
        let fields = process_transition_fields(ProcessTransition::CommittedWorking);
        apply_process_transition_to_meta(&mut meta, &fields);
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        assert_eq!(meta.attention.as_deref(), Some("working"));
        assert_eq!(meta.provenance.attention_source.as_deref(), Some("process"));
        assert_eq!(meta.provenance.attention_confidence, Some(1.0));
        assert_eq!(meta.needs_user_input, None);
    }

    #[test]
    fn user_attention_is_not_replaced_by_process_mirror() {
        let mut info = bare_info("alive");
        info.provenance.attention_source = Some("user".into());
        info.observed_status = Some("blocked".into());
        let mut owner = AttentionOwner::default();
        let token = owner.snapshot().unwrap();
        let fields = process_transition_fields(ProcessTransition::CommittedWorking);
        apply_process_transition_to_handle(&mut info, &mut owner, &fields);
        assert_eq!(info.observed_status.as_deref(), Some("blocked"));
        assert!(owner.owns(&token));
    }

    fn live_handle(id: &str) -> SessionHandle {
        live_handle_with_commands(id).0
    }

    fn live_handle_with_commands(
        id: &str,
    ) -> (
        SessionHandle,
        tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    ) {
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = bare_info("alive");
        info.id = id.to_string();
        info.lifecycle_phase = "active".into();
        info.provenance.summary_source = Some("peon".into());
        info.provenance.work_metadata_updated_at = Some("before-work".into());
        let (mut runtime, commands) = crate::runtime::session_runtime::SessionRuntime::live(
            crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
            crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
        );
        runtime.native_approval = Some(
            crate::runtime::codex_approval_application::NativeApprovalState::new(
                runtime.run_generation(),
            ),
        );
        runtime.active_prompt_kind = Some(RuntimePromptKind::Permission);
        let handle = SessionHandle {
            info,
            active_work_hook: false,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(32),
            scan_buf: String::new(),
            pending_work_signal: Some(crate::runtime::session_runtime::arm_pending_work_signal(
                "run tests",
                tokio::time::Instant::now(),
                std::time::Duration::from_secs(1),
            )),
            runtime,
            terminal_attached: false,
            resume_in_progress: true,
            capacity: crate::capacity_state::CapacityState::default(),
        };
        (handle, commands)
    }

    fn sample_meta(id: &str) -> metadata::SessionMetadata {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Session",
            "/workspace/s1",
            "running",
            "before",
            "after-activity",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Approve command?".into());
        meta.suggested_options = Some(vec!["Yes".into(), "No".into()]);
        meta.work_phase = "verifying".into();
        meta.next_action = Some("Run tests".into());
        meta.summary = Some("Updated summary".into());
        meta.metadata_source = "agent".into();
        meta.metadata_confidence = 0.9;
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("direct_agent".into());
        meta.provenance.attention_updated_at = Some("after-attention".into());
        meta.provenance.summary_source = Some("agent".into());
        meta.provenance.summary_confidence = Some(0.95);
        meta.provenance.summary_observed_at = Some("after-summary".into());
        meta.provenance.work_metadata_updated_at = Some("after-work".into());
        meta
    }

    #[test]
    fn mirror_committed_attention_enforces_agent_patch_invariants() {
        let mut handle = live_handle("s-agent");
        let meta = sample_meta("s-agent");
        let before_owner = handle.runtime.attention_owner.snapshot().unwrap();
        let before_hook_rev = handle
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();

        mirror_committed_attention(&mut handle, &meta, AttentionMirrorOptions::agent_patch());

        assert!(!handle.runtime.attention_owner.owns(&before_owner));
        assert_eq!(
            handle.info.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(handle.info.attention.as_deref(), Some("needs_you"));
        assert_eq!(handle.info.needs_user_input, Some(true));
        assert_eq!(
            handle.info.detected_question.as_deref(),
            Some("Approve command?")
        );
        assert_eq!(
            handle.info.suggested_options.as_deref(),
            Some(&["Yes".to_string(), "No".to_string()][..])
        );
        assert_eq!(
            handle.info.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(
            handle.info.provenance.attention_updated_at.as_deref(),
            Some("after-attention")
        );
        // AttentionOnly provenance sync preserves existing summary/work provenance.
        assert_eq!(
            handle.info.provenance.summary_source.as_deref(),
            Some("peon")
        );
        assert_eq!(
            handle.info.provenance.work_metadata_updated_at.as_deref(),
            Some("before-work")
        );
        assert_ne!(
            handle
                .runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            before_hook_rev
        );
        assert!(handle.pending_work_signal.is_none());
        assert_eq!(handle.runtime.active_prompt_kind, None);
    }

    #[test]
    fn full_provenance_mirror_keeps_summary_text_with_committed_provenance() {
        let mut handle = live_handle("s-summary");
        handle.info.summary = Some("Previous summary".into());
        let mut stored = sample_meta("s-summary");

        mirror_committed_attention(&mut handle, &stored, AttentionMirrorOptions::peon(false));
        assert_eq!(handle.info.summary.as_deref(), Some("Updated summary"));
        assert_eq!(
            handle.info.provenance.summary_source.as_deref(),
            Some("agent")
        );
        assert_eq!(handle.info.provenance.summary_confidence, Some(0.95));
        assert_eq!(
            handle.info.provenance.summary_observed_at.as_deref(),
            Some("after-summary")
        );

        stored.summary = None;
        stored.provenance.summary_source = None;
        stored.provenance.summary_confidence = None;
        stored.provenance.summary_observed_at = None;
        mirror_committed_attention(&mut handle, &stored, AttentionMirrorOptions::peon(false));
        assert!(handle.info.summary.is_none());
        assert!(handle.info.provenance.summary_source.is_none());
        assert!(handle.info.provenance.summary_confidence.is_none());
        assert!(handle.info.provenance.summary_observed_at.is_none());
    }

    #[test]
    fn mirror_committed_attention_distinguishes_peon_prompt_and_codex_policies() {
        // Peon with attention_written=false must NOT revoke attention_owner or native_approval.
        let mut peon_noop = live_handle("s-peon-noop");
        let meta = sample_meta("s-peon-noop");
        let owner_before = peon_noop.runtime.attention_owner.snapshot().unwrap();
        let rev_before = peon_noop
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();
        mirror_committed_attention(&mut peon_noop, &meta, AttentionMirrorOptions::peon(false));
        assert!(peon_noop.runtime.attention_owner.owns(&owner_before));
        assert_eq!(
            peon_noop
                .runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert!(peon_noop.pending_work_signal.is_some());
        assert_eq!(
            peon_noop.runtime.active_prompt_kind,
            Some(RuntimePromptKind::Permission)
        );
        assert_eq!(peon_noop.info.metadata_source.as_deref(), Some("agent"));
        assert_eq!(peon_noop.info.metadata_confidence, Some(0.9));

        // Peon with attention_written=true revokes attention_owner while preserving prompt kind.
        let mut peon_write = live_handle("s-peon-write");
        let owner_before = peon_write.runtime.attention_owner.snapshot().unwrap();
        mirror_committed_attention(&mut peon_write, &meta, AttentionMirrorOptions::peon(true));
        assert!(!peon_write.runtime.attention_owner.owns(&owner_before));
        assert_eq!(
            peon_write.info.provenance.summary_source.as_deref(),
            Some("agent")
        );

        // Prompt commit clears question fields, updates only attention provenance, sets prompt kind.
        let mut prompt = live_handle("s-prompt");
        prompt.info.needs_user_input = Some(true);
        prompt.info.detected_question = Some("stale".into());
        let owner_before = prompt.runtime.attention_owner.snapshot().unwrap();
        mirror_committed_attention(
            &mut prompt,
            &meta,
            AttentionMirrorOptions::prompt_commit(Some(RuntimePromptKind::Permission)),
        );
        assert!(!prompt.runtime.attention_owner.owns(&owner_before));
        assert_eq!(prompt.info.needs_user_input, None);
        assert_eq!(prompt.info.detected_question, None);
        assert_eq!(prompt.info.suggested_options, None);
        assert_eq!(
            prompt.info.provenance.summary_source.as_deref(),
            Some("peon")
        );
        assert_eq!(
            prompt.runtime.active_prompt_kind,
            Some(RuntimePromptKind::Permission)
        );

        // Codex hook transition clears question fields and pending_work_signal without invalidating
        // its caller-owned native_approval tracker.
        let mut codex = live_handle("s-codex");
        let rev_before = codex
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();
        mirror_committed_attention(
            &mut codex,
            &meta,
            AttentionMirrorOptions::codex_hook_transition(),
        );
        assert_eq!(codex.info.needs_user_input, None);
        assert!(codex.pending_work_signal.is_none());
        assert_eq!(
            codex
                .runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );

        // Native terminal status copies question fields and full provenance, clears
        // pending_work_signal, and preserves native_approval and active_prompt_kind.
        let mut osc = live_handle("s-osc");
        let owner_before = osc.runtime.attention_owner.snapshot().unwrap();
        let rev_before = osc
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();
        mirror_committed_attention(
            &mut osc,
            &meta,
            AttentionMirrorOptions::native_terminal_status(None),
        );
        assert!(!osc.runtime.attention_owner.owns(&owner_before));
        assert_eq!(osc.info.needs_user_input, Some(true));
        assert_eq!(osc.info.provenance.summary_source.as_deref(), Some("agent"));
        assert!(osc.pending_work_signal.is_none());
        assert_eq!(
            osc.runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert_eq!(
            osc.runtime.active_prompt_kind,
            Some(RuntimePromptKind::Permission)
        );
    }

    #[test]
    fn mirror_agent_metadata_patch_gates_attention_work_and_summary_scopes() {
        let mut handle = live_handle("s-patch");
        let meta = sample_meta("s-patch");
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        let rev_before = handle
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();

        // Work + summary without attention scope must leave attention_owner and native_approval intact.
        mirror_agent_metadata_patch(&mut handle, &meta, WriteScope::WORK, true);
        assert!(handle.runtime.attention_owner.owns(&owner_before));
        assert_eq!(
            handle
                .runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert!(handle.pending_work_signal.is_some());
        assert_eq!(handle.info.work_phase, "verifying");
        assert_eq!(handle.info.next_action.as_deref(), Some("Run tests"));
        assert_eq!(handle.info.summary.as_deref(), Some("Updated summary"));
        assert_eq!(
            handle.info.last_activity_at.as_deref(),
            Some("after-activity")
        );

        // Attention scope revokes owner, invalidates native_approval, and clears signals.
        mirror_agent_metadata_patch(&mut handle, &meta, WriteScope::ATTENTION, false);
        assert!(!handle.runtime.attention_owner.owns(&owner_before));
        assert_ne!(
            handle
                .runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert!(handle.pending_work_signal.is_none());
        assert_eq!(handle.runtime.active_prompt_kind, None);
    }

    #[test]
    fn clear_live_attention_tuple_and_lifecycle_mirrors_enforce_invariants() {
        let mut handle = live_handle("s-life");
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        handle.info.needs_user_input = Some(true);
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();

        let mut replacement_prov = metadata::MetadataProvenance::default();
        replacement_prov.attention_source = Some("process".into());
        clear_live_attention_tuple(&mut handle, Some(replacement_prov));
        assert!(!handle.runtime.attention_owner.owns(&owner_before));
        assert_eq!(handle.info.observed_status, None);
        assert_eq!(handle.info.attention, None);
        assert_eq!(handle.info.needs_user_input, None);
        assert_eq!(handle.runtime.active_prompt_kind, None);
        assert_eq!(
            handle.info.provenance.attention_source.as_deref(),
            Some("process")
        );

        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        mark_handle_ending(&mut handle, "ending-at".into());
        assert!(!handle.runtime.attention_owner.owns(&owner_before));
        assert_eq!(handle.info.lifecycle_phase, "ending");
        assert_eq!(handle.info.lifecycle, "stopping");
        assert_eq!(handle.info.last_activity_at.as_deref(), Some("ending-at"));

        handle.info.observed_status = Some("working".into());
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        refresh_ending_handle(&mut handle, "still-ending".into());
        assert!(!handle.runtime.attention_owner.owns(&owner_before));
        assert_eq!(handle.info.observed_status, None);
        assert_eq!(
            handle.info.last_activity_at.as_deref(),
            Some("still-ending")
        );

        let mut committed_meta = sample_meta("s-life");
        committed_meta.status = "ended".into();
        committed_meta.lifecycle_phase = "ended".into();
        committed_meta.lifecycle = "dead".into();
        committed_meta.attention = None;
        committed_meta.observed_status = None;
        committed_meta.final_observed_status_snapshot =
            Some(metadata::ObservedStatusSnapshotMetadata {
                value: Some("working".into()),
                source: "process".into(),
                confidence: Some(1.0),
                attention_origin: Some("process".into()),
                observed_at: Some("ended-snap".into()),
            });
        handle.resume_in_progress = true;
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        mirror_committed_lifecycle(&mut handle, &committed_meta, false);
        assert!(handle.runtime.attention_owner.owns(&owner_before));
        assert!(!handle.resume_in_progress);
        assert_eq!(
            handle.info.final_observed_status.as_deref(),
            Some("working")
        );

        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        mirror_committed_lifecycle(&mut handle, &committed_meta, true);
        assert!(!handle.runtime.attention_owner.owns(&owner_before));

        handle.resume_in_progress = true;
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        mirror_ended_lifecycle(&mut handle, "ended", Some("idle".into()), "ended-at".into());
        assert!(!handle.runtime.attention_owner.owns(&owner_before));
        assert_eq!(handle.info.lifecycle_phase, "ended");
        assert_eq!(handle.info.lifecycle, "dead");
        assert_eq!(handle.info.final_observed_status.as_deref(), Some("idle"));
        assert!(!handle.resume_in_progress);
    }

    #[test]
    fn focus_advances_terminal_fences_but_only_typing_blocks_the_completion() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "prompt-input";
        let (mut handle, _commands) = live_handle_with_commands(id);
        handle.runtime.active_prompt_kind = None;
        handle.info.attention = Some("idle".into());
        handle.info.observed_status = Some("done".into());
        handle.info.needs_user_input = None;
        handle.info.provenance.attention_source = Some("agent".into());
        handle.info.provenance.attention_origin = Some("harness_hook".into());
        let stamp = "2000-01-01T00:00:00Z";
        handle.info.provenance.attention_updated_at = Some(stamp.into());
        let generation = handle.runtime.input_generation;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        for frame in ["\x1b[O", "\x1b[I"] {
            let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, frame);
        }
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            assert_eq!(handle.runtime.input_generation, generation + 2);
            assert!(!state.peon.last_output.read().unwrap().contains_key(id));
            let expected = (stamp.to_owned(), handle.runtime.replay.next_cursor());
            assert_eq!(crate::next_prompt::begin(handle), Some(expected));
        }
        let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, "x");
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).unwrap();
        assert_eq!(handle.info.attention.as_deref(), Some("idle"));
        assert_eq!(crate::next_prompt::begin(handle), None);
        let newer = chrono::Utc::now() + chrono::Duration::seconds(1);
        handle.info.provenance.attention_updated_at = Some(newer.to_rfc3339());
        assert!(crate::next_prompt::begin(handle).is_some());
    }

    #[test]
    fn mark_committed_input_working_persists_mirrors_and_invalidates_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "s-committed-input";
        let mut meta = sample_meta(id);
        meta.provenance.attention_source = Some("process".into());
        meta.provenance.attention_origin = Some("process".into());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        let mut handle = live_handle(id);
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        handle.info.needs_user_input = Some(true);
        handle.info.provenance.attention_source = Some("process".into());
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        let rev_before = handle
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        mark_committed_input_working(
            &state,
            id,
            CommittedInput {
                output_boundary: Some(7),
                line_completed: true,
                printable_keystroke: false,
                mouse_button_event: false,
            },
        );

        let sessions = state.sessions.lock().unwrap();
        let live = sessions.get(id).unwrap();
        assert!(!live.runtime.attention_owner.owns(&owner_before));
        assert_ne!(
            live.runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert_eq!(live.info.observed_status.as_deref(), Some("working"));
        assert_eq!(live.info.attention.as_deref(), Some("working"));
        assert_eq!(live.info.needs_user_input, None);
        assert!(live.pending_work_signal.is_none());
        assert_eq!(live.runtime.active_prompt_kind, None);
        assert_eq!(live.runtime.input_generation, 1);
        assert_eq!(live.runtime.committed_input_sequence, 1);
        assert_eq!(live.runtime.min_peon_output_revision, 7);
        drop(sessions);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.observed_status.as_deref(), Some("working"));
        assert_eq!(stored.attention.as_deref(), Some("working"));
        assert_eq!(stored.needs_user_input, None);
    }

    #[test]
    fn mark_committed_input_working_detached_workspace_invalidates_native_approval() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        *state.workspace.lock().unwrap() = None;
        let id = "s-detached-committed-input";
        let mut handle = live_handle(id);
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        handle.info.needs_user_input = Some(true);
        handle.info.provenance.attention_source = Some("process".into());
        let owner_before = handle.runtime.attention_owner.snapshot().unwrap();
        let rev_before = handle
            .runtime
            .native_approval
            .as_ref()
            .unwrap()
            .hook_revision();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        mark_committed_input_working(
            &state,
            id,
            CommittedInput {
                output_boundary: Some(11),
                line_completed: true,
                printable_keystroke: false,
                mouse_button_event: false,
            },
        );

        let sessions = state.sessions.lock().unwrap();
        let live = sessions.get(id).unwrap();
        assert!(!live.runtime.attention_owner.owns(&owner_before));
        assert_ne!(
            live.runtime
                .native_approval
                .as_ref()
                .unwrap()
                .hook_revision(),
            rev_before
        );
        assert_eq!(live.info.observed_status.as_deref(), Some("working"));
        assert_eq!(live.info.attention.as_deref(), Some("working"));
        assert_eq!(live.info.needs_user_input, None);
        assert!(live.pending_work_signal.is_none());
        assert_eq!(live.runtime.active_prompt_kind, None);
        assert_eq!(live.runtime.input_generation, 1);
        assert_eq!(live.runtime.committed_input_sequence, 1);
        assert_eq!(live.runtime.min_peon_output_revision, 11);
    }

    #[test]
    fn live_attention_reason_follows_current_wait_and_clears_across_transitions() {
        use crate::runtime::session_runtime::{ClaudeElicitation, RuntimePromptKind};
        use crate::session_types::AttentionReason;

        let mut handle = live_handle("reason-transitions");
        let mut meta = crate::test_support::test_session_metadata(
            "reason-transitions",
            "Reason",
            "/tmp",
            "running",
            "2026-11-28T10:00:00Z",
            "2026-11-28T10:00:00Z",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.provenance.attention_source = Some("hook".into());
        meta.provenance.attention_origin = Some("claude_notification_hook".into());
        meta.provenance.attention_updated_at = Some("2026-11-28T10:01:00Z".into());

        // Verified permission prompt sets Approval; Peon summary-only and
        // lifecycle mirrors preserve it only when attention provenance matches.
        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::prompt_commit(Some(RuntimePromptKind::Permission)),
        );
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Approval)
        );
        mirror_committed_attention(&mut handle, &meta, AttentionMirrorOptions::peon(false));
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Approval)
        );
        mirror_committed_lifecycle(&mut handle, &meta, false);
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Approval)
        );

        // An external metadata overwrite that replaces the wait with a newer
        // timestamp or different attention provenance clears stale reason even
        // when mirrored via non-attention-writing Peon or lifecycle paths.
        let mut external_timestamp_meta = meta.clone();
        external_timestamp_meta.provenance.attention_updated_at =
            Some("2026-11-28T10:02:00Z".into());
        mirror_committed_attention(
            &mut handle,
            &external_timestamp_meta,
            AttentionMirrorOptions::peon(false),
        );
        assert_eq!(handle.info.attention_reason, None);

        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::prompt_commit(Some(RuntimePromptKind::Permission)),
        );
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Approval)
        );
        let mut external_source_meta = meta.clone();
        external_source_meta.provenance.attention_source = Some("agent".into());
        external_source_meta.provenance.attention_origin = Some("metadata_patch".into());
        mirror_committed_lifecycle(&mut handle, &external_source_meta, false);
        assert_eq!(handle.info.attention_reason, None);

        // New elicitation wait on the same session replaces Approval with Question.
        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::prompt_commit(Some(RuntimePromptKind::ClaudeElicitation(
                ClaudeElicitation::Dialog,
            ))),
        );
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Question)
        );

        // Ambiguous mixed Claude wait clears reason back to generic Needs you.
        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::prompt_commit(Some(RuntimePromptKind::ClaudeElicitation(
                ClaudeElicitation::Ambiguous,
            ))),
        );
        assert_eq!(handle.info.attention_reason, None);

        // OSC permission wait sets Approval; Peon attention write, committed input,
        // ending, and ended transitions all clear it.
        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::native_terminal_status(Some(AttentionReason::Approval)),
        );
        assert_eq!(
            handle.info.attention_reason,
            Some(AttentionReason::Approval)
        );
        mirror_committed_attention(&mut handle, &meta, AttentionMirrorOptions::peon(true));
        assert_eq!(handle.info.attention_reason, None);

        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::native_terminal_status(Some(AttentionReason::Question)),
        );
        apply_process_transition_to_handle(
            &mut handle.info,
            &mut handle.runtime.attention_owner,
            &process_transition_fields(ProcessTransition::CommittedWorking),
        );
        assert_eq!(handle.info.attention_reason, None);

        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::native_terminal_status(Some(AttentionReason::Approval)),
        );
        mark_handle_ending(&mut handle, "2026-11-28T12:00:00Z".into());
        assert_eq!(handle.info.attention_reason, None);

        handle.info.lifecycle = "alive".into();
        mirror_committed_attention(
            &mut handle,
            &meta,
            AttentionMirrorOptions::native_terminal_status(Some(AttentionReason::Approval)),
        );
        mirror_ended_lifecycle(&mut handle, "ended", None, "2026-11-28T12:01:00Z".into());
        assert_eq!(handle.info.attention_reason, None);
    }
}
