//! Attention and input rules, shared by the file and SQL persistence owners.
//! Live runtime checks and publication stay with the caller.
use super::session_transactions::{RevisionedSession, SessionTransactionError, WriteScope};
use super::{
    canonical_attention, source_priority, CurrentSummary, LabelSource, MetadataStore,
    PlanPathUpdate, PlanReference, PlanSource, SessionMetadata,
};
use crate::harness::{ResumeState, ResumeStrategy};
use crate::runtime::observed_status::{
    apply_process_transition_to_meta, process_transition_fields, ProcessTransition,
};
use crate::session_application::ManualAttention;
use serde::Serialize;

/// The summary an input saw before it was sent.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct SeenSummary {
    created_at: String,
    current: CurrentSummary,
}
impl SeenSummary {
    /// `None` when there is no summary to retire.
    pub(crate) fn read(meta: &SessionMetadata) -> Option<Self> {
        let current = CurrentSummary::read(meta);
        (current != CurrentSummary::default()).then(|| Self {
            created_at: meta.created_at.clone(),
            current,
        })
    }
    pub(crate) fn from_live(info: &crate::session_types::SessionInfo) -> Option<Self> {
        let current = CurrentSummary {
            text: info.summary.clone(),
            source: info.provenance.summary_source.clone(),
            confidence: info.provenance.summary_confidence,
            observed_at: info.provenance.summary_observed_at.clone(),
        };
        (current != CurrentSummary::default()).then(|| Self {
            created_at: info.created_at.clone(),
            current,
        })
    }
    fn clear(&self, meta: &mut SessionMetadata) -> bool {
        if meta.lifecycle != "alive"
            || meta.lifecycle_phase != "active"
            || meta.created_at != self.created_at
            || CurrentSummary::read(meta) != self.current
        {
            return false;
        }
        meta.clear_current_summary();
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum PromptStatus {
    Unknown,
    Wait,
    Work,
    Idle,
}
impl PromptStatus {
    fn observed_status(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Wait => "waiting_for_input",
            Self::Work => "working",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AgentAttention {
    pub(crate) status: String,
    pub(crate) message: Option<String>,
    pub(crate) plan_path: PlanPathUpdate,
    pub(crate) timestamp: String,
    pub(crate) source: String,
    pub(crate) confidence: f64,
    pub(crate) activate_work_hook: bool,
}

impl AgentAttention {
    pub(crate) fn event(&self, status: &str, checkpoint: Option<String>) -> super::Event {
        super::Event {
            event_type: match self.plan_path {
                PlanPathUpdate::Clear => "session.plan_path_cleared",
                PlanPathUpdate::Set(_) => "session.plan_path_set",
                PlanPathUpdate::Unchanged => "session.attention_reported",
            }
            .into(),
            timestamp: self.timestamp.clone(),
            status: status.to_string(),
            observed_status: Some(self.status.clone()),
            confidence: Some(self.confidence),
            source: checkpoint.is_some().then(|| {
                match self.source.as_str() {
                    "opencode_hook" | "antigravity_hook" => "agent",
                    source => source,
                }
                .to_string()
            }),
            summary: checkpoint,
            recommendation_id: None,
        }
    }
}

/// What the live session showed when the PTY accepted the input.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CommittedInputEvidence {
    pub(crate) codex_permission_owned: bool,
    pub(crate) harness_permission_owned: bool,
    pub(crate) is_elicitation: bool,
    pub(crate) active_work_hook: bool,
    pub(crate) observed_status: Option<String>,
    pub(crate) attention: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) enum OverrideChange {
    Set(ManualAttention),
    Automatic,
    /// Only the Peon alert carrying this timestamp.
    DismissPeon {
        attention_updated_at: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) enum AttentionMutation {
    Agent(AgentAttention),
    Prompt(PromptStatus),
    ClearPrompt,
    RetirePromptIdentity,
    CommittedInput(CommittedInputEvidence),
    PeonInputLabel {
        label: String,
        from_initial_prompt: bool,
        contextual: bool,
    },
    UserInputTopic {
        line: String,
        label_worthy: bool,
        summary: Option<SeenSummary>,
    },
    ResetTopic {
        summary: Option<SeenSummary>,
        /// The title was chosen after the reset, so it stays.
        keep_label: bool,
    },
    IdleTimeout,
    /// Output or a finished startup prompt implies the tool is working.
    CommittedWorking,
    TerminalStatus {
        observed: Option<&'static str>,
        origin: &'static str,
    },
    Override(OverrideChange),
    /// Blocks resume of the bound conversation before a native clear.
    #[cfg_attr(not(test), allow(dead_code))] // Offline qualification only.
    ClaudeDisarmResume {
        bound: String,
    },
    #[cfg_attr(not(test), allow(dead_code))] // Offline qualification only.
    ClaudeRetireIdentity {
        retired: String,
    },
}

/// Facts the record alone does not show the caller.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) enum AttentionEffect {
    #[default]
    None,
    Agent {
        plan_changed: bool,
    },
    Topic {
        seeded_label: bool,
        summary_cleared: bool,
    },
    OverrideNotLive,
    /// Already automatic, showing this attention.
    OverrideUnchanged {
        attention: Option<String>,
    },
}

type Applied = (Option<WriteScope>, AttentionEffect);

impl AttentionMutation {
    pub(crate) fn valid(&self) -> bool {
        !matches!(self, Self::Agent(report) if !report.confidence.is_finite())
    }

    pub(crate) fn apply(&self, meta: &mut SessionMetadata) -> Applied {
        let attention = |changed: bool| {
            (
                changed.then_some(WriteScope::ATTENTION),
                AttentionEffect::None,
            )
        };
        let descriptive =
            |changed: bool| (changed.then_some(WriteScope::NONE), AttentionEffect::None);
        match self {
            Self::Agent(report) => apply_agent(meta, report),
            Self::Prompt(status) => attention(apply_prompt(meta, *status)),
            Self::ClearPrompt => attention(clear_prompt(meta)),
            Self::RetirePromptIdentity => descriptive(
                meta.resume
                    .as_mut()
                    .is_some_and(|resume| resume.harness_session_id.take().is_some()),
            ),
            Self::CommittedInput(evidence) => attention(apply_committed_input(meta, evidence)),
            Self::PeonInputLabel {
                label,
                from_initial_prompt,
                contextual,
            } => descriptive(apply_peon_label(
                meta,
                label,
                *from_initial_prompt,
                *contextual,
            )),
            Self::UserInputTopic {
                line,
                label_worthy,
                summary,
            } => {
                let summary_cleared = summary.as_ref().is_some_and(|seen| seen.clear(meta));
                let seeded_label = *label_worthy && seeds_input_label(meta);
                if seeded_label {
                    set_label(meta, line.clone(), LabelSource::TerminalInput);
                }
                meta.last_user_input = Some(line.clone());
                topic(seeded_label, summary_cleared)
            }
            Self::ResetTopic {
                summary,
                keep_label,
            } => {
                let summary_cleared = summary.as_ref().is_some_and(|seen| seen.clear(meta));
                if !keep_label && meta.label_source != LabelSource::User {
                    let placeholder = crate::session_types::placeholder_label(&meta.id);
                    set_label(meta, placeholder, LabelSource::Placeholder);
                }
                topic(false, summary_cleared)
            }
            Self::IdleTimeout => attention(apply_idle_timeout(meta)),
            Self::CommittedWorking => attention(apply_committed_working(meta)),
            Self::TerminalStatus { observed, origin } => {
                attention(apply_terminal_status(meta, *observed, origin))
            }
            Self::Override(change) => apply_override(meta, change),
            Self::ClaudeDisarmResume { bound } => descriptive(claude_disarm(meta, bound)),
            Self::ClaudeRetireIdentity { retired } => descriptive(claude_retire(meta, retired)),
        }
    }
}

impl MetadataStore {
    /// `intent` runs inside the session's write lane.
    pub(crate) fn apply_attention(
        &self,
        id: &str,
        intent: impl FnOnce() -> AttentionMutation,
    ) -> Result<(Option<RevisionedSession>, AttentionEffect), SessionTransactionError> {
        let mut effect = AttentionEffect::None;
        let saved = self.mutate_session_decided(id, |meta| {
            let (scope, applied) = intent().apply(meta);
            effect = applied;
            Ok(scope)
        })?;
        Ok((saved, effect))
    }
}

fn topic(seeded_label: bool, summary_cleared: bool) -> Applied {
    (
        Some(WriteScope {
            summary: summary_cleared,
            ..WriteScope::NONE
        }),
        AttentionEffect::Topic {
            seeded_label,
            summary_cleared,
        },
    )
}

fn set_label(meta: &mut SessionMetadata, label: String, source: LabelSource) {
    meta.label = label;
    meta.label_source = source;
    meta.label_from_initial_prompt = false;
    meta.label_context_refined = false;
}

/// A descriptive input names the session only while nothing better does.
pub(crate) fn seeds_input_label(meta: &SessionMetadata) -> bool {
    (meta.label == crate::session_types::placeholder_label(&meta.id)
        || meta.label_from_initial_prompt)
        && meta.label_source.accepts_peon()
}

fn apply_agent(meta: &mut SessionMetadata, report: &AgentAttention) -> Applied {
    // Only the application path with validated OpenCode/Antigravity authority supplies these tags.
    // Durable source priority and provenance remain at the existing agent tier.
    let antigravity_hook = report.source == "antigravity_hook";
    let opencode_hook = report.source == "opencode_hook" || antigravity_hook;
    let source = if opencode_hook {
        "agent"
    } else {
        &report.source
    };
    let status = report.status.as_str();
    let message = report.message.as_deref();
    let mut summary_changed = message.is_some();
    let existing = meta.provenance.attention_source_or(&meta.metadata_source);
    if !source_priority::can_overwrite(source, existing, meta.provenance.attention_age_secs()) {
        return (None, AttentionEffect::None);
    }
    // A prompt message is a snapshot of a resolved request, not ongoing work.
    // Preserve newer descriptive snapshots and incomplete/unknown provenance.
    let prompt_summary = matches!(
        meta.summary.as_deref(),
        Some("OpenCode is asking for an answer")
            | Some("OpenCode is asking for a permission decision")
            | Some("OpenCode needs an answer or permission decision")
    );
    let summary_precedes_attention = meta
        .provenance
        .summary_observed_at
        .as_deref()
        .zip(meta.provenance.attention_updated_at.as_deref())
        .and_then(|(summary, attention)| {
            Some(
                chrono::DateTime::parse_from_rfc3339(summary).ok()?
                    <= chrono::DateTime::parse_from_rfc3339(attention).ok()?,
            )
        })
        .unwrap_or(false);
    if opencode_hook
        && meta.harness == "opencode"
        && matches!(status, "working" | "idle")
        && message.is_none()
        && meta.provenance.summary_source.as_deref() == Some("agent")
        && prompt_summary
        && summary_precedes_attention
    {
        meta.clear_current_summary();
        summary_changed = true;
    }
    meta.observed_status = Some(status.to_string());
    if meta.lifecycle == "alive" {
        meta.attention = canonical_attention(Some(status));
    }
    if let Some(message) = message {
        meta.replace_current_summary(message, source, report.confidence, &report.timestamp);
    }
    let preserve_user_selection = source != "user"
        && meta
            .plan_path
            .as_ref()
            .is_some_and(|reference| reference.source == PlanSource::UserSelected);
    let plan_changed = match &report.plan_path {
        PlanPathUpdate::Clear if !preserve_user_selection => meta.plan_path.take().is_some(),
        PlanPathUpdate::Set(path) if !preserve_user_selection => {
            let reference = Some(PlanReference {
                worktree_root: None,
                relative_path: path.clone(),
                source: PlanSource::HookReported,
            });
            let changed = meta.plan_path != reference;
            meta.plan_path = reference;
            changed
        }
        _ => false,
    };
    meta.last_activity = report.timestamp.clone();
    meta.provenance.attention_source = Some(
        if source == "codex_hook" {
            "agent"
        } else {
            source
        }
        .to_string(),
    );
    meta.provenance.attention_confidence = Some(report.confidence);
    meta.provenance.attention_origin = Some(
        match source {
            "codex_hook" => "harness_hook",
            "agent" if antigravity_hook => "harness_hook",
            "agent" => "direct_agent",
            "user" => "user",
            "peon" => "peon",
            "debug" => "debug",
            "process" => "process",
            _ => "backend_inference",
        }
        .to_string(),
    );
    if report.activate_work_hook {
        clear_question(meta);
    }
    (
        Some(WriteScope {
            summary: summary_changed,
            ..WriteScope::ATTENTION
        }),
        AttentionEffect::Agent { plan_changed },
    )
}

fn clear_question(meta: &mut SessionMetadata) {
    meta.needs_user_input = None;
    meta.detected_question = None;
    meta.suggested_options = None;
}

fn set_attention_owner(
    meta: &mut SessionMetadata,
    source: &str,
    origin: &str,
    confidence: Option<f64>,
) {
    meta.provenance.attention_source = Some(source.into());
    meta.provenance.attention_origin = Some(origin.into());
    meta.provenance.attention_confidence = confidence;
}

fn apply_prompt(meta: &mut SessionMetadata, status: PromptStatus) -> bool {
    if meta.attention_source() == "user" {
        return false;
    }
    let status = status.observed_status();
    meta.observed_status = Some(status.into());
    if meta.lifecycle == "alive" {
        meta.attention = canonical_attention(Some(status));
    }
    clear_question(meta);
    set_attention_owner(meta, "process", "process", Some(1.0));
    true
}

fn release_attention(meta: &mut SessionMetadata) {
    meta.observed_status = None;
    meta.attention = None;
    clear_question(meta);
    set_attention_owner(meta, "unknown", "process", None);
}

fn clear_prompt(meta: &mut SessionMetadata) -> bool {
    if meta.attention_source() == "user" {
        return false;
    }
    release_attention(meta);
    true
}

fn apply_committed_input(meta: &mut SessionMetadata, input: &CommittedInputEvidence) -> bool {
    if meta.lifecycle != "alive" || meta.attention_source() == "user" {
        return false;
    }
    let waiting = meta.observed_status.as_deref() == Some("waiting_for_input");
    let needs_you = meta.attention.as_deref() == Some("needs_you");
    let codex_permission = input.codex_permission_owned
        && waiting
        && needs_you
        && meta.attention_source() == "agent"
        && matches!(meta.attention_origin(), "native_codex" | "harness_hook");
    let harness_permission = input.harness_permission_owned
        && waiting
        && needs_you
        && meta.attention_source() == "process"
        && meta.attention_origin() == "process";
    let input_wait = !input.is_elicitation
        && (!input.active_work_hook
            || matches!(
                meta.attention_source(),
                "unknown" | "debug" | "backend_inference" | "process" | "peon"
            ))
        && meta.observed_status == input.observed_status
        && meta.attention == input.attention
        && waiting;
    if !codex_permission && !harness_permission && !input_wait && !process_may_overwrite(meta) {
        return false;
    }
    apply_process_transition_to_meta(
        meta,
        &process_transition_fields(ProcessTransition::CommittedWorking),
    );
    true
}

fn apply_committed_working(meta: &mut SessionMetadata) -> bool {
    if !process_may_overwrite(meta) {
        return false;
    }
    apply_process_transition_to_meta(
        meta,
        &process_transition_fields(ProcessTransition::CommittedWorking),
    );
    true
}

/// Terminal evidence can replace its tool's hooks, never separate user or agent
/// attention. An unknown status (`observed` is `None`) only withdraws its own.
pub(crate) fn terminal_status_may_replace(
    observed: Option<&str>,
    own_origin: &str,
    source: &str,
    origin: &str,
) -> bool {
    match (source, origin) {
        ("user", _) => false,
        ("agent", origin) if origin != "harness_hook" => false,
        (_, origin) if origin == own_origin => true,
        _ => observed.is_some(),
    }
}

fn apply_terminal_status(
    meta: &mut SessionMetadata,
    observed: Option<&str>,
    own_origin: &str,
) -> bool {
    if meta.lifecycle != "alive"
        || meta.lifecycle_phase != "active"
        || !terminal_status_may_replace(
            observed,
            own_origin,
            meta.attention_source(),
            meta.attention_origin(),
        )
    {
        return false;
    }
    meta.observed_status = observed.map(str::to_owned);
    meta.attention = canonical_attention(observed);
    clear_question(meta);
    let source = observed.map_or("unknown", |_| "backend_inference");
    set_attention_owner(meta, source, own_origin, Some(0.8));
    true
}

fn process_may_overwrite(meta: &SessionMetadata) -> bool {
    source_priority::can_overwrite(
        "process",
        meta.attention_source(),
        meta.attention_age_secs(),
    )
}

fn apply_peon_label(
    meta: &mut SessionMetadata,
    label: &str,
    from_initial_prompt: bool,
    contextual: bool,
) -> bool {
    if (from_initial_prompt && !meta.label_from_initial_prompt)
        || !meta.label_source.accepts_peon()
        || meta.label_context_refined
    {
        return false;
    }
    meta.label = label.to_string();
    meta.label_source = if from_initial_prompt {
        LabelSource::InitialPrompt
    } else {
        LabelSource::Peon
    };
    meta.label_context_refined = contextual;
    true
}

fn apply_idle_timeout(meta: &mut SessionMetadata) -> bool {
    if meta.harness == "antigravity"
        || meta.status != "running"
        || meta.lifecycle != "alive"
        || meta.lifecycle_phase != "active"
        || !matches!(meta.observed_status.as_deref(), None | Some("working"))
        || !process_may_overwrite(meta)
    {
        return false;
    }
    apply_process_transition_to_meta(
        meta,
        &process_transition_fields(ProcessTransition::IdleTimeout),
    );
    true
}

fn apply_override(meta: &mut SessionMetadata, change: &OverrideChange) -> Applied {
    if meta.lifecycle != "alive" || meta.lifecycle_phase != "active" {
        return (None, AttentionEffect::OverrideNotLive);
    }
    match change {
        OverrideChange::Set(choice) => {
            meta.observed_status = Some(choice.observed_status().into());
            meta.attention = Some(choice.canonical_attention().into());
            clear_question(meta);
            set_attention_owner(meta, "user", "user", Some(1.0));
        }
        OverrideChange::Automatic => {
            if meta.attention_source() != "user" {
                let attention = meta.attention.clone();
                return (None, AttentionEffect::OverrideUnchanged { attention });
            }
            release_attention(meta);
        }
        OverrideChange::DismissPeon {
            attention_updated_at,
        } => {
            if !is_peon_wait(
                meta.provenance.attention_source.as_deref(),
                meta.provenance.attention_updated_at.as_deref(),
                meta.attention.as_deref(),
                meta.observed_status.as_deref(),
                attention_updated_at,
            ) {
                return (None, AttentionEffect::None);
            }
            release_attention(meta);
        }
    }
    (Some(WriteScope::ATTENTION), AttentionEffect::None)
}

/// The timestamp belongs to the displayed alert. A later prompt may already
/// own either the runtime or the persisted record.
pub(crate) fn is_peon_wait(
    source: Option<&str>,
    updated_at: Option<&str>,
    attention: Option<&str>,
    observed_status: Option<&str>,
    displayed_at: &str,
) -> bool {
    source == Some("peon")
        && updated_at == Some(displayed_at)
        && attention == Some("needs_you")
        && observed_status == Some("waiting_for_input")
}

fn is_live_claude(meta: &SessionMetadata) -> bool {
    meta.harness == "claude-code" && meta.lifecycle == "alive" && meta.lifecycle_phase == "active"
}

fn claude_disarm(meta: &mut SessionMetadata, bound: &str) -> bool {
    let live = is_live_claude(meta);
    let Some(memory) = meta.resume.as_mut() else {
        return false;
    };
    if !live
        || memory.state != ResumeState::Available
        || memory.harness_session_id.as_deref() != Some(bound)
    {
        return false;
    }
    memory.state = ResumeState::Unavailable;
    memory.latest_fallback = false;
    memory.preferred_strategy = ResumeStrategy::Exact;
    true
}

fn claude_retire(meta: &mut SessionMetadata, retired: &str) -> bool {
    let live = is_live_claude(meta);
    let Some(memory) = meta.resume.as_mut() else {
        return false;
    };
    if !live
        || memory.state != ResumeState::Unavailable
        || memory.latest_fallback
        || memory.harness_session_id.as_deref() != Some(retired)
    {
        return false;
    }
    memory.harness_session_id = None;
    memory.latest_fallback = false;
    memory.preferred_strategy = ResumeStrategy::Exact;
    true
}
