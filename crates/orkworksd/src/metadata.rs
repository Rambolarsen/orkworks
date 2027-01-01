pub(crate) mod agent_patch;
pub(crate) mod atomic_write;
pub(crate) mod attention_mutations;
pub(crate) mod hook_observation;
pub(crate) mod internal_mutations;
pub(crate) mod lifecycle_mutations;
pub(crate) mod provenance;
pub(crate) mod session_reader;
pub(crate) mod session_storage;
pub(crate) mod session_transactions;
mod workspace_memory;
pub(crate) use provenance::MetadataProvenance;
use session_storage::SessionStorage;
pub(crate) use workspace_memory::{
    BoundSettingsCleanup, Edit as WorkspaceMemoryEdit, SettingsCleanup,
};

#[cfg(test)]
use crate::harness::ResumeState;
use crate::harness::{ResumeMemory, ResumeStrategy};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tracing::warn;

pub const TERMINAL_OUTPUT_MAX_LINES: usize = 1_000;
/// A single persisted record can be as large as the partial-persist byte cap
/// (`MAX_PARTIAL_PERSIST_BYTES` in `runtime::session_runtime`), so the
/// line-count limit alone cannot bound on-disk size. This byte budget is
/// enforced alongside it during trim/read.
pub const TERMINAL_OUTPUT_MAX_BYTES: u64 = 1 * 1024 * 1024;
/// Trim target sits below the trigger ceiling so a chatty session doesn't
/// force a full file read+rewrite on nearly every append once it first hits
/// the ceiling — the headroom absorbs several appends before trim fires again.
const TERMINAL_OUTPUT_TRIM_TARGET_BYTES: u64 = TERMINAL_OUTPUT_MAX_BYTES * 3 / 4;
const TERMINAL_OUTPUT_TRIM_TARGET_LINES: usize = TERMINAL_OUTPUT_MAX_LINES * 3 / 4;
const TERMINAL_OUTPUT_RECORD_PREFIX: char = '\u{001e}';
const TERMINAL_OUTPUT_FILE_MARKER: &str = "\u{001e}orkworks-terminal-v1";

/// Single owner of the metadata source-priority ladder (issue #400).
///
/// The MVP spec defines the ladder as
/// `user > agent > peon > backend_inference > process > unknown > debug`.
/// Every metadata-source merge entry point routes its overwrite decision
/// through [`source_priority::can_overwrite`], so "can source X overwrite
/// source Y" is answerable from this one file instead of being re-derived
/// per write path. The harness session-ID merge
/// ([`MetadataStore::merge_harness_session_report`]) is deliberately a
/// separate mechanism: it gates resume-memory writes on captured
/// confidence rather than on this ladder.
///
/// Two deliberate decisions are encoded here:
///
/// - **Peon→agent/hook staleness window: 15 seconds.** Peon reacting to genuinely
///   fresh terminal output is exactly the correction a stuck attention
///   signal needs, so the window is short: long enough to avoid Peon's
///   inference racing/flickering against a hook signal that just landed,
///   short enough that a deterministic hook's `waiting_for_input` doesn't
///   leave the UI stuck for minutes after fresh terminal output shows the
///   user answered and work resumed. This resolves the historical
///   300s-vs-15s contradiction (the 300s variant had no production caller)
///   in favor of 15 seconds.
/// - **Debug testing exception.** The ladder puts `debug` last, but debug
///   injection exists to drive live sessions whose state is `process` or
///   `peon`; a spec-literal reading would make the debug endpoint a no-op
///   on every real session. Debug therefore overwrites every source except
///   the two live-signal tiers (`user`, `agent`/`codex_hook`).
pub mod source_priority {
    /// Seconds Peon must wait before it may overwrite a fresh
    /// `agent`- or `codex_hook`-sourced status. See the module docs for the
    /// rationale.
    const PEON_AGENT_OVERWRITE_SECS: u64 = 15;

    fn rank(source: &str) -> u8 {
        match source {
            "user" => 7,
            "agent" | "codex_hook" => 6,
            "peon" => 5,
            "backend_inference" => 4,
            "process" => 3,
            "debug" => 1,
            // Absent and unrecognized sources sit with `unknown`.
            _ => 2,
        }
    }

    /// Returns whether a write from `incoming` may overwrite state currently
    /// owned by `existing`, where `existing_age_secs_ago` is the seconds
    /// since the session metadata was last modified (None when unknown).
    /// Equal-priority writes are turn boundaries and always apply.
    pub(crate) fn can_overwrite(
        incoming: &str,
        existing: &str,
        existing_age_secs_ago: Option<u64>,
    ) -> bool {
        if incoming == "debug" {
            return !matches!(existing, "user" | "agent" | "codex_hook");
        }
        if incoming == "peon" && matches!(existing, "agent" | "codex_hook") {
            return existing_age_secs_ago.is_some_and(|age| age > PEON_AGENT_OVERWRITE_SECS);
        }
        if rank(incoming) < rank(existing) {
            return false;
        }
        true
    }
}

/// Outcome of a Peon inference merge. `SkippedHigherPriority` reports that
/// the merge enforced the source-priority ladder itself, so callers must not
/// treat the inference as landed; `permanent_hold` is true when the
/// untouchable `user` source owns the current state and the Peon scheduler
/// should park the session instead of retrying.
#[derive(Debug, PartialEq, Eq)]
pub enum PeonMergeOutcome {
    Applied,
    SkippedHigherPriority { permanent_hold: bool },
}

#[derive(Clone, Copy)]
pub enum PeonAttentionPolicy<'a> {
    Infer,
    NonPrompt,
    /// An observed terminal-status channel owns attention; summaries still merge.
    PreserveAttention,
    PreserveHook {
        status: &'a str,
        confidence: f64,
        source: &'a str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(crate) enum TerminalOutputRecord {
    Legacy(String),
    Raw { text: String, delimiter: String },
}

impl TerminalOutputRecord {
    pub(crate) fn legacy(text: impl Into<String>) -> Self {
        Self::Legacy(text.into())
    }

    pub(crate) fn raw(text: impl Into<String>, delimiter: impl Into<String>) -> Self {
        Self::Raw {
            text: text.into(),
            delimiter: delimiter.into(),
        }
    }

    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Legacy(text) | Self::Raw { text, .. } => text,
        }
    }
}

impl PartialEq<String> for TerminalOutputRecord {
    fn eq(&self, other: &String) -> bool {
        self.text() == other
    }
}

impl PartialEq<&str> for TerminalOutputRecord {
    fn eq(&self, other: &&str) -> bool {
        self.text() == *other
    }
}

impl From<&str> for TerminalOutputRecord {
    fn from(value: &str) -> Self {
        Self::raw(value, "")
    }
}

#[derive(Serialize, Deserialize)]
struct StoredTerminalOutputRecord {
    v: u8,
    text: String,
    delimiter: String,
}

#[derive(Serialize)]
struct StoredTerminalOutputRecordRef<'a> {
    v: u8,
    text: &'a str,
    delimiter: &'a str,
}

fn encode_terminal_output_record(record: &TerminalOutputRecord) -> String {
    let (text, delimiter) = match record {
        TerminalOutputRecord::Legacy(text) => (text.as_str(), ""),
        TerminalOutputRecord::Raw { text, delimiter } => (text.as_str(), delimiter.as_str()),
    };
    format!(
        "{TERMINAL_OUTPUT_RECORD_PREFIX}{}",
        serde_json::to_string(&StoredTerminalOutputRecordRef {
            v: 1,
            text,
            delimiter,
        })
        .expect("terminal output records serialize")
    )
}

fn decode_terminal_output_record(line: &str) -> TerminalOutputRecord {
    let Some(json) = line.strip_prefix(TERMINAL_OUTPUT_RECORD_PREFIX) else {
        return TerminalOutputRecord::legacy(line);
    };
    match serde_json::from_str::<StoredTerminalOutputRecord>(json) {
        Ok(StoredTerminalOutputRecord {
            v: 1,
            text,
            delimiter,
        }) if matches!(delimiter.as_str(), "" | "\n" | "\r\n") => {
            TerminalOutputRecord::raw(text, delimiter)
        }
        _ => TerminalOutputRecord::legacy(line),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub(crate) enum PlanPathUpdate {
    #[default]
    Unchanged,
    Clear,
    Set(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlanReference {
    #[serde(rename = "worktreeRoot", skip_serializing_if = "Option::is_none")]
    pub(crate) worktree_root: Option<String>,
    #[serde(rename = "relativePath")]
    pub(crate) relative_path: String,
    pub(crate) source: PlanSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlanSource {
    Legacy,
    UserSelected,
    AgentReported,
    HookReported,
    TerminalFallback,
    GitHistory,
    GitWorktree,
}

impl<'de> Deserialize<'de> for PlanReference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Legacy(String),
            Anchored {
                #[serde(rename = "worktreeRoot")]
                worktree_root: Option<String>,
                #[serde(rename = "relativePath")]
                relative_path: String,
                source: PlanSource,
            },
        }
        Ok(match Stored::deserialize(deserializer)? {
            Stored::Legacy(relative_path) => Self {
                worktree_root: None,
                relative_path,
                source: PlanSource::Legacy,
            },
            Stored::Anchored {
                worktree_root,
                relative_path,
                source,
            } => Self {
                worktree_root,
                relative_path,
                source,
            },
        })
    }
}

impl std::ops::Deref for PlanReference {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        &self.relative_path
    }
}
impl From<String> for PlanReference {
    fn from(relative_path: String) -> Self {
        Self {
            worktree_root: None,
            relative_path,
            source: PlanSource::Legacy,
        }
    }
}
impl From<&str> for PlanReference {
    fn from(relative_path: &str) -> Self {
        relative_path.to_string().into()
    }
}
impl std::fmt::Display for PlanReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.relative_path.fmt(f)
    }
}

impl<'de> Deserialize<'de> for PlanPathUpdate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Option::<String>::deserialize(deserializer)? {
            Some(path) => Self::Set(path),
            None => Self::Clear,
        })
    }
}

fn default_connectivity() -> String {
    "online".into()
}

fn default_work_phase() -> String {
    "unknown".into()
}

fn default_lifecycle_phase() -> String {
    String::new()
}

fn default_lifecycle() -> String {
    "alive".into()
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObservedStatusSnapshotMetadata {
    #[serde(
        rename = "attentionOrigin",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub attention_origin: Option<String>,
    pub value: Option<String>,
    pub source: String,
    pub confidence: Option<f64>,
    #[serde(rename = "observedAt")]
    pub observed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResumeOption {
    pub strategy: ResumeStrategy,
    pub label: String,
    pub available: bool,
    pub preferred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ResumeOption {
    pub(crate) fn new(
        strategy: ResumeStrategy,
        label: &'static str,
        available: bool,
        reason: Option<&'static str>,
    ) -> Self {
        Self {
            strategy,
            label: label.into(),
            available,
            preferred: false,
            reason: reason.map(str::to_string),
        }
    }
}

pub(crate) const MAX_CONTINUATION_HANDOVER_BYTES: usize = 8 * 1024;
pub(crate) const MAX_CONTINUATION_INITIAL_PROMPT_BYTES: usize =
    MAX_CONTINUATION_HANDOVER_BYTES + 512;
const MAX_CONTINUATION_ID_BYTES: usize = 128;
const MAX_CONTINUATION_INDEX: u32 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationLineage {
    pub lineage_id: String,
    pub predecessor_session_id: String,
    pub continuation_index: u32,
    pub handover_digest: String,
}

impl ContinuationLineage {
    pub fn validate(&self) -> Result<(), &'static str> {
        let valid_id = |value: &str| {
            !value.is_empty()
                && value.len() <= MAX_CONTINUATION_ID_BYTES
                && value.trim() == value
                && !value.chars().any(char::is_control)
        };
        if !valid_id(&self.lineage_id) {
            return Err("invalid continuation lineageId");
        }
        if !valid_id(&self.predecessor_session_id) {
            return Err("invalid continuation predecessorSessionId");
        }
        if self.continuation_index < 1 || self.continuation_index > MAX_CONTINUATION_INDEX {
            return Err("invalid continuationIndex");
        }
        if self.handover_digest.len() != 64
            || !self
                .handover_digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err("invalid continuation handoverDigest");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetadata {
    #[serde(flatten, default)]
    pub provenance: MetadataProvenance,
    pub id: String,
    pub label: String,
    #[serde(rename = "labelSource", default)]
    pub label_source: LabelSource,
    /// Whether the current label came only from the bootstrap prompt. The
    /// first later descriptive terminal input may replace it once.
    #[serde(
        rename = "labelFromInitialPrompt",
        default,
        skip_serializing_if = "is_false"
    )]
    pub label_from_initial_prompt: bool,
    /// One contextual Peon refinement per conversation topic (ADR 0098).
    #[serde(rename = "labelContextRefined", default)]
    pub label_context_refined: bool,
    pub workspace: String,
    pub task: String,
    #[serde(rename = "harnessId", alias = "harness", default)]
    pub harness: String,
    #[serde(rename = "modelId", alias = "model", default)]
    pub model: String,
    pub cwd: String,
    #[serde(
        rename = "worktreeBinding",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub worktree_binding: Option<crate::session_location::WorktreeBinding>,
    pub status: String,
    #[serde(rename = "workPhase", alias = "phase", default = "default_work_phase")]
    pub work_phase: String,
    #[serde(rename = "lifecyclePhase", default = "default_lifecycle_phase")]
    pub lifecycle_phase: String,
    #[serde(default = "default_lifecycle")]
    pub lifecycle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<String>,
    #[serde(rename = "planPath", skip_serializing_if = "Option::is_none")]
    pub plan_path: Option<PlanReference>,
    #[serde(default = "default_connectivity")]
    pub connectivity: String,
    #[serde(rename = "terminalOutcome", skip_serializing_if = "Option::is_none")]
    pub terminal_outcome: Option<String>,
    #[serde(
        rename = "startupFailure",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::startup_failure::deserialize_optional"
    )]
    pub(crate) startup_failure: Option<crate::startup_failure::StartupFailure>,
    #[serde(
        rename = "pendingTerminalStatus",
        skip_serializing_if = "Option::is_none"
    )]
    pub pending_terminal_status: Option<String>,
    #[serde(rename = "observedStatus")]
    pub observed_status: Option<String>,
    #[serde(
        rename = "endingObservedStatusSnapshot",
        skip_serializing_if = "Option::is_none"
    )]
    pub ending_observed_status_snapshot: Option<ObservedStatusSnapshotMetadata>,
    #[serde(
        rename = "finalObservedStatusSnapshot",
        skip_serializing_if = "Option::is_none"
    )]
    pub final_observed_status_snapshot: Option<ObservedStatusSnapshotMetadata>,
    pub summary: Option<String>,
    #[serde(rename = "nextAction")]
    pub next_action: Option<String>,
    #[serde(rename = "needsUserInput")]
    pub needs_user_input: Option<bool>,
    #[serde(rename = "detectedQuestion")]
    pub detected_question: Option<String>,
    #[serde(rename = "suggestedOptions")]
    pub suggested_options: Option<Vec<String>>,
    #[serde(rename = "blockerDescription")]
    pub blocker_description: Option<String>,
    #[serde(rename = "failedCommand")]
    pub failed_command: Option<String>,
    #[serde(rename = "failedTest")]
    pub failed_test: Option<String>,
    #[serde(rename = "capacityHints")]
    pub capacity_hints: Option<Vec<String>>,
    #[serde(rename = "peonLastInference")]
    pub peon_last_inference: Option<String>,
    #[serde(
        rename = "modelProviderId",
        alias = "providerId",
        skip_serializing_if = "Option::is_none"
    )]
    pub provider_id: Option<String>,
    #[serde(
        rename = "modelProviderLabel",
        alias = "providerLabel",
        skip_serializing_if = "Option::is_none"
    )]
    pub provider_label: Option<String>,
    #[serde(rename = "providerModel", skip_serializing_if = "Option::is_none")]
    pub provider_model: Option<String>,
    #[serde(rename = "providerState", skip_serializing_if = "Option::is_none")]
    pub provider_state: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "lastActivity")]
    pub last_activity: String,
    #[serde(rename = "lastOutputAt", skip_serializing_if = "Option::is_none")]
    pub last_output_at: Option<String>,
    #[serde(rename = "metadataSource")]
    pub metadata_source: String,
    #[serde(rename = "metadataConfidence")]
    pub metadata_confidence: f64,
    #[serde(rename = "repoRoot")]
    pub repo_root: Option<String>,
    pub branch: Option<String>,
    pub dirty: Option<bool>,
    #[serde(rename = "changedFiles")]
    pub changed_files: Option<usize>,
    #[serde(rename = "isWorktree")]
    pub is_worktree: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<ResumeMemory>,
    #[serde(rename = "resumeOptions", default)]
    pub resume_options: Vec<ResumeOption>,
    #[serde(
        rename = "harnessSessionIdSource",
        skip_serializing_if = "Option::is_none"
    )]
    pub harness_session_id_source: Option<String>,
    #[serde(
        rename = "harnessSessionIdConfidence",
        skip_serializing_if = "Option::is_none"
    )]
    pub harness_session_id_confidence: Option<f64>,
    #[serde(
        rename = "harnessSessionIdCapturedAt",
        skip_serializing_if = "Option::is_none"
    )]
    pub harness_session_id_captured_at: Option<String>,
    #[serde(rename = "resumedFrom", skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
    #[serde(
        rename = "continuationLineage",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub continuation_lineage: Option<ContinuationLineage>,
    #[serde(rename = "lastUserInput", skip_serializing_if = "Option::is_none")]
    pub last_user_input: Option<String>,
}

impl SessionMetadata {
    pub(crate) fn attention_source(&self) -> &str {
        self.provenance.attention_source_or(&self.metadata_source)
    }

    pub(crate) fn attention_confidence(&self) -> f64 {
        self.provenance
            .attention_confidence
            .unwrap_or(self.metadata_confidence)
    }

    pub(crate) fn attention_origin(&self) -> &str {
        self.provenance
            .attention_origin
            .as_deref()
            .unwrap_or("legacy_unknown")
    }

    pub(crate) fn attention_age_secs(&self) -> Option<u64> {
        self.provenance.attention_age_secs()
    }

    pub(crate) fn clear_manual_attention_ownership(&mut self) {
        if self.attention_source() == "user" {
            self.provenance.attention_source = Some("unknown".into());
            self.provenance.attention_origin = Some("process".into());
            self.provenance.attention_confidence = None;
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LabelSource {
    Placeholder,
    InitialPrompt,
    TerminalInput,
    Peon,
    Codex,
    User,
    Legacy,
}

impl Default for LabelSource {
    fn default() -> Self {
        Self::Legacy
    }
}

impl LabelSource {
    pub(crate) fn is_automatic(self) -> bool {
        matches!(
            self,
            Self::Placeholder
                | Self::InitialPrompt
                | Self::TerminalInput
                | Self::Peon
                | Self::Codex
        )
    }

    pub(crate) fn accepts_peon(self) -> bool {
        matches!(
            self,
            Self::Placeholder
                | Self::InitialPrompt
                | Self::TerminalInput
                | Self::Peon
                | Self::Legacy
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    pub timestamp: String,
    pub status: String,
    #[serde(rename = "observedStatus")]
    pub observed_status: Option<String>,
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(
        rename = "recommendationId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub recommendation_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceMemory {
    #[serde(
        rename = "lastActiveSessionId",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_active_session_id: Option<String>,
    #[serde(rename = "lastActiveAt", skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<String>,
    #[serde(
        rename = "activeHarnessIds",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub active_harness_ids: Vec<String>,
    #[serde(rename = "activeHarnessRevision", default)]
    pub active_harness_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexHookObservation {
    pub fingerprint: String,
    #[serde(rename = "observedAt")]
    pub observed_at: String,
}

pub(crate) fn normalize_session_metadata(mut meta: SessionMetadata) -> SessionMetadata {
    meta.work_phase = normalize_work_phase(&meta.work_phase);

    if meta.lifecycle_phase.is_empty() {
        meta.lifecycle_phase = default_lifecycle_phase_for_status(&meta.status);
    }

    if meta.lifecycle == "alive" {
        meta.lifecycle = match meta.lifecycle_phase.as_str() {
            "creating" => "creating",
            "ending" => "stopping",
            "ended" => "dead",
            _ => "alive",
        }
        .into();
    }
    if meta.attention.is_none() && meta.lifecycle == "alive" {
        meta.attention = match meta.observed_status.as_deref() {
            Some("stale" | "done") => Some("idle".into()),
            Some("waiting_for_input") => Some("needs_you".into()),
            Some("working" | "idle" | "blocked" | "failed" | "capped") => {
                meta.observed_status.clone()
            }
            _ => None,
        };
    }

    if meta.lifecycle_phase == "ending" && meta.status != "running" {
        meta.status = "running".into();
    }

    let inferred_terminal_outcome = match meta.status.as_str() {
        "ended" => Some("ended"),
        "killed" => Some("killed"),
        "error" => Some("error"),
        _ => None,
    };

    if inferred_terminal_outcome.is_some() && meta.terminal_outcome.is_none() {
        meta.terminal_outcome = inferred_terminal_outcome.map(str::to_string);
    }

    if inferred_terminal_outcome.is_some() && meta.connectivity == "online" {
        meta.connectivity = "offline".into();
    }

    if meta.lifecycle_phase != "ending" {
        meta.pending_terminal_status = None;
        meta.ending_observed_status_snapshot = None;
    }

    if meta.lifecycle_phase == "ending" && meta.pending_terminal_status.is_none() {
        meta.lifecycle_phase = "ended".into();
        meta.status = "error".into();
        meta.terminal_outcome = Some("error".into());
        meta.connectivity = "offline".into();
    }

    if meta.lifecycle_phase == "ended" && meta.final_observed_status_snapshot.is_none() {
        meta.final_observed_status_snapshot = Some(
            meta.ending_observed_status_snapshot
                .clone()
                .or_else(|| snapshot_from_legacy_observed_status(&meta))
                .unwrap_or_else(|| canonical_null_snapshot("recovery", None)),
        );
    }

    if matches!(
        meta.lifecycle_phase.as_str(),
        "creating" | "ending" | "ended"
    ) {
        meta.observed_status = None;
    }

    if meta.lifecycle != "alive" {
        meta.attention = None;
    }

    if matches!(meta.status.as_str(), "ended" | "killed" | "error") {
        meta.lifecycle_phase = "ended".into();
        if meta.final_observed_status_snapshot.is_none() {
            meta.final_observed_status_snapshot = Some(
                snapshot_from_legacy_observed_status(&meta)
                    .unwrap_or_else(|| canonical_null_snapshot("recovery", None)),
            );
        }
        meta.pending_terminal_status = None;
        meta.ending_observed_status_snapshot = None;
        meta.observed_status = None;
    }

    meta
}

fn normalize_work_phase(raw: &str) -> String {
    match raw {
        "ideation" | "implementation" | "review" | "debugging" | "unknown" => raw.to_string(),
        "" => "unknown".into(),
        _ => "unknown".into(),
    }
}

pub(crate) fn canonical_attention(raw: Option<&str>) -> Option<String> {
    match raw {
        Some("waiting_for_input") => Some("needs_you".into()),
        Some("stale" | "done") => Some("idle".into()),
        Some("unknown" | "working" | "idle" | "blocked" | "failed" | "capped") => {
            raw.map(str::to_string)
        }
        _ => None,
    }
}

fn default_lifecycle_phase_for_status(status: &str) -> String {
    match status {
        "creating" => "creating".into(),
        "running" => "active".into(),
        "ended" | "killed" | "error" => "ended".into(),
        _ => "active".into(),
    }
}

fn snapshot_from_legacy_observed_status(
    meta: &SessionMetadata,
) -> Option<ObservedStatusSnapshotMetadata> {
    meta.observed_status
        .as_ref()
        .map(|status| ObservedStatusSnapshotMetadata {
            attention_origin: Some(meta.attention_origin().to_string()),
            value: Some(status.clone()),
            source: if meta.attention_source().is_empty() {
                "recovery".into()
            } else {
                meta.attention_source().to_string()
            },
            confidence: Some(meta.attention_confidence()),
            observed_at: Some(meta.last_activity.clone()),
        })
}

pub(crate) fn canonical_null_snapshot(
    source: &str,
    observed_at: Option<String>,
) -> ObservedStatusSnapshotMetadata {
    ObservedStatusSnapshotMetadata {
        attention_origin: None,
        value: None,
        source: source.into(),
        confidence: None,
        observed_at,
    }
}

/// Statuses that need a live process; without one the session is orphaned.
pub(crate) fn is_orphan_candidate(status: &str) -> bool {
    matches!(status, "running" | "creating")
}

/// Completes the lifecycle of a session orphaned by a previous daemon run.
///
/// Sessions found "running"/"creating" on workspace open have no live process.
/// A session persisted mid-`ending` must consume its `pending_terminal_status`
/// as the final status here — writing a bare terminal `status` while
/// `lifecycle_phase` stays "ending" would be reverted by
/// `normalize_session_metadata`, which forces `status` back to "running" for
/// in-flight endings.
pub(crate) fn reconcile_orphaned_session(mut meta: SessionMetadata, now: &str) -> SessionMetadata {
    let final_status = if meta.lifecycle_phase == "ending" {
        meta.pending_terminal_status
            .take()
            .unwrap_or_else(|| "error".into())
    } else {
        "ended".into()
    };
    if meta.final_observed_status_snapshot.is_none() {
        meta.final_observed_status_snapshot = Some(
            meta.ending_observed_status_snapshot
                .clone()
                .or_else(|| snapshot_from_legacy_observed_status(&meta))
                .unwrap_or_else(|| canonical_null_snapshot("recovery", Some(now.to_string()))),
        );
    }
    meta.lifecycle_phase = "ended".into();
    meta.lifecycle = "dead".into();
    meta.attention = None;
    meta.terminal_outcome = Some(final_status.clone());
    meta.status = final_status;
    meta.connectivity = "offline".into();
    meta.pending_terminal_status = None;
    meta.ending_observed_status_snapshot = None;
    meta.observed_status = None;
    meta.clear_manual_attention_ownership();
    meta.last_activity = now.to_string();
    meta
}

#[cfg(test)]
pub(crate) fn assert_session_metadata_serializes_connectivity_terminal_outcome_and_last_activity() {
    let meta = SessionMetadata {
        worktree_binding: None,
        provenance: Default::default(),
        id: "s1".into(),
        label: "Test".into(),
        label_source: LabelSource::Legacy,
        label_from_initial_prompt: false,
        label_context_refined: false,
        workspace: "/tmp".into(),
        task: String::new(),
        harness: String::new(),
        model: String::new(),
        cwd: "/tmp".into(),
        status: "ended".into(),
        work_phase: "unknown".into(),
        lifecycle_phase: "ended".into(),
        lifecycle: "dead".into(),
        attention: None,
        plan_path: None,
        connectivity: "offline".into(),
        terminal_outcome: Some("ended".into()),
        startup_failure: None,
        pending_terminal_status: None,
        observed_status: None,
        ending_observed_status_snapshot: None,
        final_observed_status_snapshot: Some(canonical_null_snapshot("recovery", None)),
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
        created_at: "2026-06-28T09:00:00Z".into(),
        last_activity: "2026-06-28T09:05:00Z".into(),
        last_output_at: Some("2026-06-28T09:06:00Z".into()),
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
    };

    let raw = serde_json::to_value(&meta).unwrap();
    assert_eq!(raw["connectivity"], "offline");
    assert_eq!(raw["terminalOutcome"], "ended");
    assert_eq!(raw["lastActivity"], "2026-06-28T09:05:00Z");
    assert_eq!(raw["lastOutputAt"], "2026-06-28T09:06:00Z");
}

#[cfg(test)]
#[test]
fn session_metadata_serializes_connectivity_terminal_outcome_and_last_activity() {
    assert_session_metadata_serializes_connectivity_terminal_outcome_and_last_activity();
}

#[cfg(test)]
#[test]
fn session_metadata_reads_legacy_phase_and_projects_final_observed_status() {
    let raw = r#"{
      "id":"s1",
      "label":"Test",
      "workspace":"/tmp",
      "task":"",
      "harnessId":"",
      "modelId":"",
      "cwd":"/tmp",
      "status":"ended",
      "phase":"review",
      "createdAt":"now",
      "lastActivity":"now",
      "metadataSource":"process",
      "metadataConfidence":1.0,
      "observedStatus":"blocked"
    }"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    assert_eq!(meta.work_phase, "review");
    assert_eq!(meta.lifecycle_phase, "ended");
    assert_eq!(
        meta.final_observed_status_snapshot
            .as_ref()
            .and_then(|x| x.value.as_deref()),
        Some("blocked")
    );
}

#[cfg(test)]
#[test]
fn normalizes_legacy_runtime_and_observer_values_to_canonical_state() {
    let raw = r#"{"id":"canonical","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","lifecyclePhase":"active","observedStatus":"stale","createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());

    assert_eq!(meta.lifecycle, "alive");
    assert_eq!(meta.attention.as_deref(), Some("idle"));
}

#[cfg(test)]
#[test]
fn normalize_terminal_legacy_metadata_builds_canonical_null_snapshot() {
    let raw = r#"{"id":"s2","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"ended","createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    let snap = meta.final_observed_status_snapshot.unwrap();
    assert_eq!(snap.value, None);
    assert_eq!(snap.source, "recovery");
    assert_eq!(snap.confidence, None);
    assert_eq!(snap.observed_at, None);
}

#[cfg(test)]
#[test]
fn normalize_invalid_ending_without_pending_status_becomes_error_ended() {
    let raw = r#"{"id":"s3","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","lifecyclePhase":"ending","createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    assert_eq!(meta.lifecycle_phase, "ended");
    assert_eq!(meta.status, "error");
}

#[cfg(test)]
#[test]
fn normalize_unknown_legacy_phase_to_unknown_work_phase() {
    let raw = r#"{"id":"s4","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","phase":"freeform","createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    assert_eq!(meta.work_phase, "unknown");
}

#[cfg(test)]
#[test]
fn normalize_pending_terminal_status_outside_ending_to_null_and_clear_live_observed_status() {
    let raw = r#"{"id":"s5","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"ended","lifecyclePhase":"ended","pendingTerminalStatus":"killed","observedStatus":"blocked","createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    assert_eq!(meta.pending_terminal_status, None);
    assert_eq!(meta.observed_status, None);
}

#[cfg(test)]
#[test]
fn normalize_recovery_prefers_existing_final_snapshot() {
    let raw = r#"{"id":"s6","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","lifecyclePhase":"ending","pendingTerminalStatus":"ended","finalObservedStatusSnapshot":{"value":"done","source":"peon","confidence":0.9,"observedAt":"now"},"createdAt":"now","lastActivity":"now","metadataSource":"process","metadataConfidence":1.0}"#;
    let meta = normalize_session_metadata(serde_json::from_str(raw).unwrap());
    assert_eq!(
        meta.final_observed_status_snapshot
            .as_ref()
            .and_then(|x| x.value.as_deref()),
        Some("done")
    );
}

#[cfg(test)]
#[test]
fn reconcile_orphaned_mid_ending_session_consumes_pending_status_and_survives_normalize() {
    let raw = r#"{"id":"s7","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","lifecyclePhase":"ending","pendingTerminalStatus":"killed","endingObservedStatusSnapshot":{"value":"blocked","source":"peon","confidence":0.8,"observedAt":"before"},"createdAt":"now","lastActivity":"now","metadataSource":"peon","metadataConfidence":0.8}"#;
    let meta = reconcile_orphaned_session(serde_json::from_str(raw).unwrap(), "later");
    assert_eq!(meta.status, "killed");
    assert_eq!(meta.lifecycle_phase, "ended");
    assert_eq!(meta.terminal_outcome.as_deref(), Some("killed"));
    assert_eq!(meta.pending_terminal_status, None);
    assert_eq!(meta.ending_observed_status_snapshot, None);
    assert_eq!(
        meta.final_observed_status_snapshot
            .as_ref()
            .and_then(|x| x.value.as_deref()),
        Some("blocked")
    );

    // A read of the reconciled file must not flip the session back to running.
    let normalized = normalize_session_metadata(
        serde_json::from_str(&serde_json::to_string(&meta).unwrap()).unwrap(),
    );
    assert_eq!(normalized.status, "killed");
    assert_eq!(normalized.lifecycle_phase, "ended");
}

#[cfg(test)]
#[test]
fn reconcile_orphaned_running_session_freezes_legacy_observed_status() {
    let raw = r#"{"id":"s8","label":"T","workspace":"/tmp","task":"","harnessId":"","modelId":"","cwd":"/tmp","status":"running","lifecyclePhase":"active","observedStatus":"blocked","createdAt":"now","lastActivity":"now","metadataSource":"peon","metadataConfidence":0.8}"#;
    let meta = reconcile_orphaned_session(serde_json::from_str(raw).unwrap(), "later");
    assert_eq!(meta.status, "ended");
    assert_eq!(meta.lifecycle_phase, "ended");
    assert_eq!(meta.observed_status, None);
    assert_eq!(
        meta.final_observed_status_snapshot
            .as_ref()
            .and_then(|x| x.value.as_deref()),
        Some("blocked")
    );
}

pub const HARNESS_SESSION_ID_MIN_LEN: usize = 3;
pub const HARNESS_SESSION_ID_MAX_LEN: usize = 512;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HarnessSessionReport {
    pub harness_session_id: String,
    pub source: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HarnessSessionMergeResult {
    Accepted,
    IgnoredLowerConfidence,
    IgnoredIdentityChange,
    IgnoredUnchanged,
    NotFound,
    Invalid,
    PersistFailed,
}

/// Exact identity fields read or committed by one metadata transaction.
/// This is an internal result, never a persisted or wire capability.
pub(crate) struct HarnessSessionIdentity {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) harness: String,
    pub(crate) resume: Option<ResumeMemory>,
    pub(crate) label_source: LabelSource,
}
impl HarnessSessionIdentity {
    pub(crate) fn read(meta: &SessionMetadata) -> Self {
        Self {
            id: meta.id.clone(),
            created_at: meta.created_at.clone(),
            harness: meta.harness.clone(),
            resume: meta.resume.clone(),
            label_source: meta.label_source,
        }
    }
}
pub(crate) struct HarnessSessionMerge {
    pub(crate) result: HarnessSessionMergeResult,
    pub(crate) identity: Option<HarnessSessionIdentity>,
}
impl HarnessSessionMerge {
    pub(crate) fn status(result: HarnessSessionMergeResult) -> Self {
        Self {
            result,
            identity: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionMergeResult {
    Accepted,
    Ignored,
    NotFound,
    /// The signal was accepted but could not be persisted; callers must not
    /// acknowledge it as delivered (the hook needs a non-2xx so it can retry).
    PersistFailed,
}

/// Writes `contents` to `path` via a temp file in the same directory plus an
/// atomic rename, so readers never observe a partially written file and a
/// mid-write kill cannot corrupt the previous contents. Flush the staged file
/// before replacement and the containing directory afterward (native
/// write-through publication on Windows). A post-publication sync failure is
/// an error, but does not mean that the old bytes remain visible.
pub(crate) fn write_atomic(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    write_atomic_bytes(path, contents.as_bytes())
}

/// Byte-level variant of [`write_atomic`] for payloads that are not UTF-8,
/// such as the raw terminal transcript.
fn write_atomic_bytes(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    let staged = atomic_write::stage(path, contents)?;
    atomic_write::publish(staged, path, || {})
}

fn corrupt_session_path(path: &std::path::Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".corrupt");
    path.with_file_name(name)
}

pub fn valid_harness_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() >= HARNESS_SESSION_ID_MIN_LEN
        && id.len() <= HARNESS_SESSION_ID_MAX_LEN
        && !id.contains(char::is_whitespace)
}

pub fn valid_harness_session_report(report: &HarnessSessionReport) -> bool {
    valid_harness_session_id(&report.harness_session_id)
        && !report.source.trim().is_empty()
        && (0.0..=1.0).contains(&report.confidence)
}

/// Validate the optional lifecycle pair without granting replacement authority.
pub(crate) fn valid_harness_session_report_context(
    report: &HarnessSessionReport,
    session_start_source: Option<&str>,
    session_start_event: Option<&str>,
) -> bool {
    if !valid_harness_session_report(report)
        || session_start_source.is_some() != session_start_event.is_some()
    {
        return false;
    }
    if session_start_source.is_none() {
        return true;
    }
    match report.source.as_str() {
        "codex_hook" => {
            session_start_event == Some("SessionStart")
                && session_start_source.is_some_and(|source| {
                    matches!(source, "startup" | "resume" | "clear" | "compact")
                })
        }
        "claude_hook" => {
            session_start_event == Some("SessionStart") && session_start_source == Some("clear")
        }
        "copilot_hook" => {
            session_start_event == Some("sessionStart") && session_start_source == Some("new")
        }
        _ => false,
    }
}

pub fn valid_hook_fingerprint(fingerprint: &str) -> bool {
    fingerprint.len() == 64 && fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EventFileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Debug)]
struct SummaryCheckpointCacheEntry {
    stamp: Option<EventFileStamp>,
    latest: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct SessionWriteToken {
    session: String,
    write: crate::runtime::observed_status::AttentionWriteToken,
}

/// An input can retire only the summary it saw before dispatch. A volatile
/// identity distinguishes identical accepted writes without changing JSON.
pub(crate) struct SummaryWritePosition {
    /// `None` in a SQL workspace, which compares the summary alone.
    owner: Option<Arc<()>>,
    seen: attention_mutations::SeenSummary,
}

impl SummaryWritePosition {
    /// From live state, so terminal input never waits for the store.
    pub(crate) fn from_live(info: &crate::session_types::SessionInfo) -> Option<Self> {
        attention_mutations::SeenSummary::from_live(info).map(|seen| Self { owner: None, seen })
    }

    pub(crate) fn seen(&self) -> attention_mutations::SeenSummary {
        self.seen.clone()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct CurrentSummary {
    text: Option<String>,
    source: Option<String>,
    confidence: Option<f64>,
    observed_at: Option<String>,
}

impl CurrentSummary {
    fn read(meta: &SessionMetadata) -> Self {
        Self {
            text: meta.summary.clone(),
            source: meta.provenance.summary_source.clone(),
            confidence: meta.provenance.summary_confidence,
            observed_at: meta.provenance.summary_observed_at.clone(),
        }
    }

    fn write(self, meta: &mut SessionMetadata) {
        meta.summary = self.text;
        meta.provenance.summary_source = self.source;
        meta.provenance.summary_confidence = self.confidence;
        meta.provenance.summary_observed_at = self.observed_at;
    }
}

impl SessionMetadata {
    fn replace_current_summary(
        &mut self,
        text: &str,
        source: &str,
        confidence: f64,
        observed_at: &str,
    ) {
        CurrentSummary {
            text: Some(text.into()),
            source: Some(source.into()),
            confidence: Some(confidence),
            observed_at: Some(observed_at.into()),
        }
        .write(self);
    }

    fn clear_current_summary(&mut self) {
        CurrentSummary::default().write(self);
    }
}

pub(crate) const STRICT_METADATA_MAX_BYTES: usize = 64 * 1024;

/// Narrow owned handle for workspace integration files, never session metadata.
#[derive(Clone)]
pub(crate) struct IntegrationMetadata {
    observations: Arc<hook_observation::Store>,
}
impl IntegrationMetadata {
    pub(crate) fn read_codex_hook_observation(&self) -> Option<CodexHookObservation> {
        self.observations.read()
    }
    pub(crate) fn clear_codex_hook_observation(&self) -> std::io::Result<()> {
        self.observations.clear()
    }
    pub(crate) fn claim_codex_integration(&self) -> Option<hook_observation::IntegrationClaim> {
        self.observations.try_integration()
    }
}

pub struct MetadataStore {
    sql_store: Option<Arc<crate::session_store::SessionStore>>,
    workspace_memory: Arc<workspace_memory::Owner>,
    session_reader: Arc<session_reader::SessionReader>,
    hook_observations: Arc<hook_observation::Store>,
    pub(crate) branch_documents: Arc<crate::branch_documents_store::Store>,
    pub(crate) organization: Arc<crate::session_archive::OrganizationStore>,
    root: PathBuf,
    session_writes: Mutex<HashMap<String, crate::runtime::observed_status::AttentionOwner>>,
    summary_writes: Mutex<HashMap<String, Arc<()>>>,
    session_write_locks: session_reader::SessionWriteLocks,
    terminal_output_locks: Arc<Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>>,
    summary_checkpoints: Arc<Mutex<HashMap<String, SummaryCheckpointCacheEntry>>>,
    #[cfg(test)]
    after_event_write: Mutex<Option<Box<dyn Fn(&Path) + Send>>>,
    #[cfg(test)]
    pub(crate) before_terminal_output_write: Arc<Mutex<Option<Box<dyn Fn(&str) + Send>>>>,
}

/// Lightweight per-session handle for terminal output persistence so callers can
/// release `AppState.workspace` before performing file I/O while still serializing
/// appends, trims, reads, and event deletion for the same session ID and keeping
/// the workspace lease alive for the duration of the I/O.
pub(crate) struct TerminalOutputHandle {
    root: PathBuf,
    session_lock: Arc<Mutex<()>>,
    _lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    #[cfg(test)]
    before_terminal_output_write: Arc<Mutex<Option<Box<dyn Fn(&str) + Send>>>>,
}

impl TerminalOutputHandle {
    pub(crate) fn append_records(&self, id: &str, records: &[TerminalOutputRecord]) {
        if records.is_empty() {
            return;
        }
        let _guard = self.session_lock.lock().unwrap();
        #[cfg(test)]
        if let Some(hook) = self.before_terminal_output_write.lock().unwrap().as_ref() {
            hook(id);
        }
        append_terminal_output_records_unlocked(&self.root, id, records);
    }

    pub(crate) fn trim(&self, id: &str, max_lines: usize) {
        let _guard = self.session_lock.lock().unwrap();
        trim_terminal_output_unlocked(&self.root, id, max_lines);
    }

    pub(crate) fn read_output_and_size(
        &self,
        id: &str,
        max_lines: usize,
    ) -> (Vec<TerminalOutputRecord>, Option<(u16, u16)>) {
        let _guard = self.session_lock.lock().unwrap();
        (
            read_terminal_output_unlocked(&self.root, id, max_lines),
            read_terminal_size_unlocked(&self.root, id),
        )
    }
}

impl MetadataStore {
    /// Fixture access only. Production code must pass on the selection made at
    /// workspace open, including when it builds a second store for one root.
    #[cfg(test)]
    pub fn new(root: &Path) -> Self {
        Self::with_storage(root, SessionStorage::LegacyJson)
    }

    pub(crate) fn with_storage(root: &Path, storage: SessionStorage) -> Self {
        let session_write_locks = Arc::new(Mutex::new(HashMap::new()));
        Self {
            workspace_memory: workspace_memory::Owner::new(root),
            sql_store: None,
            session_reader: session_reader::SessionReader::new(
                root,
                storage,
                session_write_locks.clone(),
            ),
            branch_documents: Arc::new(crate::branch_documents_store::Store::new(root)),
            hook_observations: hook_observation::Store::new(root),
            root: root.to_path_buf(),
            organization: Arc::new(crate::session_archive::OrganizationStore::with_storage(
                root, storage,
            )),
            session_writes: Mutex::new(HashMap::new()),
            summary_writes: Mutex::new(HashMap::new()),
            session_write_locks,
            terminal_output_locks: Arc::new(Mutex::new(HashMap::new())),
            summary_checkpoints: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(test)]
            after_event_write: Mutex::new(None),
            #[cfg(test)]
            before_terminal_output_write: Arc::new(Mutex::new(None)),
        }
    }

    // Same-workspace adoption retains its live memory fence even though other
    // metadata readers/owners are rebuilt for the new workspace generation.
    pub(crate) fn reopen_with_shared_workspace_memory(&self) -> Self {
        let mut reopened = Self::with_storage(&self.root, self.session_storage());
        reopened.sql_store = self.sql_store.clone();
        reopened.workspace_memory = self.workspace_memory.clone();
        reopened.terminal_output_locks = self.terminal_output_locks.clone();
        reopened
    }

    fn terminal_output_lock(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.terminal_output_locks.lock().unwrap();
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(id.to_owned(), Arc::downgrade(&lock));
        lock
    }

    pub(crate) fn terminal_output_handle(
        &self,
        id: &str,
        lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    ) -> TerminalOutputHandle {
        TerminalOutputHandle {
            root: self.root.clone(),
            session_lock: self.terminal_output_lock(id),
            _lease: lease,
            #[cfg(test)]
            before_terminal_output_write: self.before_terminal_output_write.clone(),
        }
    }

    pub(crate) fn integration_metadata(&self) -> IntegrationMetadata {
        IntegrationMetadata {
            observations: self.hook_observations.clone(),
        }
    }

    /// Fixture access only. Production code must use `session_records_dir`,
    /// which refuses once the workspace no longer keeps sessions in JSON.
    #[cfg(test)]
    pub fn sessions_dir(&self) -> PathBuf {
        self.session_reader.records_dir_for_test().to_owned()
    }

    pub(crate) fn session_records_dir(&self) -> std::io::Result<&Path> {
        self.session_reader.records_dir()
    }

    /// The open SQL owner of an activated workspace. Kept beside the storage
    /// selection so the two cannot disagree.
    pub(crate) fn sql_store(&self) -> Option<&Arc<crate::session_store::SessionStore>> {
        self.sql_store.as_ref()
    }

    pub(crate) fn attach_sql_store(&mut self, store: Arc<crate::session_store::SessionStore>) {
        debug_assert_eq!(self.session_storage(), SessionStorage::ActivatedSql);
        self.sql_store = Some(store);
    }

    pub(crate) fn session_storage(&self) -> SessionStorage {
        self.session_reader.storage()
    }

    fn session_record_path(&self, id: &str) -> std::io::Result<PathBuf> {
        self.session_reader.record_path(id)
    }

    pub fn root_path(&self) -> PathBuf {
        self.root.clone()
    }

    #[cfg(test)]
    fn session_write_lock(&self, id: &str) -> Arc<Mutex<()>> {
        session_reader::session_write_lock(&self.session_write_locks, id)
    }

    fn with_session_write_lock<T>(&self, id: &str, operation: impl FnOnce() -> T) -> T {
        session_reader::with_session_write_lock(&self.session_write_locks, id, operation)
    }

    pub fn events_dir(&self) -> PathBuf {
        self.root.join("events")
    }

    pub fn workspace_memory_path(&self) -> PathBuf {
        self.root.join("workspace.json")
    }

    #[cfg(test)]
    pub fn codex_hook_observation_path(&self) -> PathBuf {
        self.root.join("codex-hook-observation.json")
    }

    #[cfg(test)]
    pub fn read_codex_hook_observation(&self) -> Option<CodexHookObservation> {
        self.hook_observations.read()
    }

    pub(crate) fn hook_observation_owner(&self) -> Arc<hook_observation::Store> {
        self.hook_observations.clone()
    }

    pub(crate) fn hook_observation_stamp(&self) -> hook_observation::Stamp {
        self.hook_observations.stamp()
    }

    #[cfg(test)]
    pub fn write_codex_hook_observation(&self, observation: &CodexHookObservation) {
        if let Err(error) = self.hook_observations.write(observation) {
            warn!(error_kind = ?error.kind(), "failed to write Codex hook observation");
        }
    }

    #[cfg(test)]
    pub fn clear_codex_hook_observation(&self) {
        if let Err(error) = self.hook_observations.clear() {
            warn!(error_kind = ?error.kind(), "failed to clear Codex hook observation");
        }
    }

    pub fn read_workspace_memory(&self) -> Option<WorkspaceMemory> {
        let data = fs::read_to_string(self.workspace_memory_path()).ok()?;
        serde_json::from_str(&data).ok()
    }

    #[cfg(test)]
    pub fn write_workspace_memory(&self, memory: &WorkspaceMemory) {
        if let Err(e) = self.try_write_workspace_memory(memory) {
            warn!(error_kind = ?e.kind(), "failed to write workspace memory");
        }
    }

    // Memory-only capture; bind the original directory outside application guards.
    pub(crate) fn capture_settings_cleanup(&self) -> SettingsCleanup {
        self.workspace_memory.capture_cleanup()
    }

    pub(crate) fn edit_workspace_memory(&self) -> std::io::Result<workspace_memory::Edit> {
        self.workspace_memory.edit()
    }

    #[cfg(test)]
    fn try_write_workspace_memory(&self, memory: &WorkspaceMemory) -> std::io::Result<()> {
        self.edit_workspace_memory()?.write(memory)
    }

    /// Fails only when JSON is not this workspace's session storage. Cleanup
    /// treats IDs missing from this list as deleted, so that refusal must not
    /// be flattened into an empty list.
    pub fn read_all_sessions(&self) -> std::io::Result<Vec<SessionMetadata>> {
        let entries = match fs::read_dir(self.session_records_dir()?) {
            Ok(entries) => entries,
            Err(_) => return Ok(vec![]),
        };
        let mut sessions: Vec<SessionMetadata> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("json"))
            .filter_map(|entry| self.session_reader.read_path(&entry.path()))
            .collect();
        sessions.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(sessions)
    }

    /// Reads and parses one session file. A file that exists but does not
    /// parse is quarantined (renamed to `<id>.json.corrupt`) and logged, so a
    /// corrupt session disappears from the list observably instead of
    /// silently — and only once, not on every poll.
    fn load_session_file(
        path: &std::path::Path,
        quarantine: impl FnOnce(&str, serde_json::Error),
    ) -> Option<SessionMetadata> {
        let data = match crate::durable_file::read_metadata_string(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                warn!(error_kind = ?e.kind(), "failed to read session file");
                return None;
            }
        };
        match serde_json::from_str::<SessionMetadata>(&data) {
            Ok(meta) => {
                let mut meta = normalize_session_metadata(meta);
                meta.provenance.hydrate_legacy(
                    &meta.metadata_source,
                    meta.metadata_confidence,
                    fs::metadata(path)
                        .ok()
                        .and_then(|stamp| stamp.modified().ok()),
                );
                Some(meta)
            }
            Err(e) => {
                #[cfg(test)]
                session_reader::testing::before_quarantine(path);
                quarantine(&data, e);
                None
            }
        }
    }

    /// Persists a session atomically: the JSON is written to a temp file in
    /// the same directory and renamed into place, so a process killed
    /// mid-write leaves the previous valid file, never a truncated one.
    pub fn try_write_session(&self, meta: &SessionMetadata) -> std::io::Result<()> {
        self.try_write_session_owned(meta).map(|_| ())
    }

    pub(crate) fn try_write_session_owned(
        &self,
        meta: &SessionMetadata,
    ) -> std::io::Result<Option<SessionWriteToken>> {
        self.with_session_write_lock(&meta.id, || self.write_session_file(meta))
    }

    /// A preassigned child ID must never replace a prior session, including
    /// an unreadable record or one moved aside by quarantine.
    pub(crate) fn try_create_session(
        &self,
        meta: &SessionMetadata,
    ) -> Result<(), session_transactions::SessionTransactionError> {
        use session_transactions::{MetadataRevision, RevisionedSession, SessionTransactionError};
        use std::io::{Error, ErrorKind};

        self.with_session_write_lock(&meta.id, || {
            fs::create_dir_all(self.session_records_dir()?)?;
            let path = self.session_record_path(&meta.id)?;
            match fs::symlink_metadata(corrupt_session_path(&path)) {
                Ok(_) => return Err(SessionTransactionError::Conflict),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let json = serde_json::to_vec_pretty(&RevisionedSession {
                metadata: meta.clone(),
                revision: MetadataRevision::default().next()?,
            })
            .map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
            let staged = atomic_write::stage(&path, &json)?;
            // Only an occupied final name is an ID conflict. For example,
            // creating a blocked records directory can also return AlreadyExists.
            match crate::durable_file::publish_new(&staged, &path) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    return Err(SessionTransactionError::Conflict)
                }
                result => result?,
            }
            drop(staged);
            let _ = self.accept_session_write(&meta.id);
            self.accept_summary_write(&meta.id);
            atomic_write::sync_parent(&path)?;
            Ok(())
        })
    }

    /// Native observations arbitrate and publish inside the shared session
    /// lane; the returned token proves ownership of that exact attention
    /// replacement until another accepted attention write.
    pub(crate) fn try_mutate_session_owned(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut SessionMetadata) -> std::io::Result<bool>,
    ) -> std::io::Result<Option<SessionWriteToken>> {
        self.mutate_owned_attention_inner(id, None, mutate)
            .map(|accepted| accepted.and_then(|(_, token)| token))
    }

    /// Snapshot the current attention proof and record in the same session lane.
    pub(crate) fn read_owned_attention(
        &self,
        id: &str,
    ) -> std::io::Result<Option<(SessionMetadata, SessionWriteToken)>> {
        self.with_session_write_lock(id, || {
            let Some(record) = self.try_read_revisioned_session(id)? else {
                return Ok(None);
            };
            let token = self
                .session_writes
                .lock()
                .unwrap()
                .get(id)
                .and_then(|owner| owner.snapshot())
                .map(|write| SessionWriteToken {
                    session: id.to_owned(),
                    write,
                });
            Ok(token.map(|token| (record.metadata, token)))
        })
    }

    /// Conditional attention mutation. The returned record is exactly what was
    /// persisted; None ownership after exhaustion still reports the accepted write.
    pub(crate) fn mutate_owned_attention(
        &self,
        id: &str,
        expected: &SessionWriteToken,
        mutate: impl FnOnce(&mut SessionMetadata) -> std::io::Result<bool>,
    ) -> std::io::Result<Option<(SessionMetadata, Option<SessionWriteToken>)>> {
        self.mutate_owned_attention_inner(id, Some(expected), mutate)
    }

    fn mutate_owned_attention_inner(
        &self,
        id: &str,
        expected: Option<&SessionWriteToken>,
        mutate: impl FnOnce(&mut SessionMetadata) -> std::io::Result<bool>,
    ) -> std::io::Result<Option<(SessionMetadata, Option<SessionWriteToken>)>> {
        self.with_session_write_lock(id, || {
            let path = self.session_record_path(id)?;
            if let Some(expected) = expected {
                let owners = self.session_writes.lock().unwrap();
                if expected.session != id
                    || !owners
                        .get(id)
                        .is_some_and(|owner| owner.owns(&expected.write))
                {
                    return Ok(None);
                }
            }
            let mut latest = self.try_read_revisioned_session(id)?.ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "session record missing")
            })?;
            if !mutate(&mut latest.metadata)? {
                return Ok(None);
            }
            if latest.metadata.id != id {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "session identity changed",
                ));
            }
            latest.metadata.provenance.attention_updated_at =
                Some(crate::workspace_runtime::iso_now());
            latest.revision = latest.revision.next()?;
            let json = serde_json::to_string_pretty(&latest)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
            let staged = atomic_write::stage(&path, json.as_bytes())?;
            let mut token = None;
            atomic_write::publish(staged, &path, || token = self.accept_session_write(id))?;
            Ok(Some((latest.metadata, token)))
        })
    }

    // Called after successful replacement while the per-session lock is held.
    fn accept_session_write(&self, id: &str) -> Option<SessionWriteToken> {
        self.session_writes
            .lock()
            .unwrap()
            .entry(id.to_owned())
            .or_default()
            .accepted_write()
            .map(|write| SessionWriteToken {
                session: id.to_owned(),
                write,
            })
    }

    // Access the summary owner only within the existing per-session write lane.
    fn accept_summary_write(&self, id: &str) {
        self.summary_writes
            .lock()
            .unwrap()
            .insert(id.to_owned(), Arc::new(()));
    }

    pub(crate) fn capture_summary_write_position(
        &self,
        id: &str,
    ) -> std::io::Result<Option<SummaryWritePosition>> {
        self.with_session_write_lock(id, || {
            let Some(record) = self.try_read_revisioned_session(id)? else {
                return Ok(None);
            };
            let Some(seen) = attention_mutations::SeenSummary::read(&record.metadata) else {
                return Ok(None);
            };
            let owner = self
                .summary_writes
                .lock()
                .unwrap()
                .entry(id.to_owned())
                .or_insert_with(|| Arc::new(()))
                .clone();
            Ok(Some(SummaryWritePosition {
                owner: Some(owner),
                seen,
            }))
        })
    }

    /// Call inside the write lane. `None` once another summary was accepted. The
    /// rule compares the text too, for legacy writes outside the sidecar lane.
    pub(crate) fn unreplaced_summary(
        &self,
        id: &str,
        expected: Option<&SummaryWritePosition>,
    ) -> Option<attention_mutations::SeenSummary> {
        let expected = expected?;
        let expected_owner = expected.owner.as_ref()?;
        self.summary_writes
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|owner| Arc::ptr_eq(owner, expected_owner))
            .then(|| expected.seen.clone())
    }

    /// Serializes the ownership check and replacement with cooperating writers
    /// for this session. Direct agent JSON writes are NOT serialized by this
    /// lock; native clears remain separately disabled in production for that reason.
    #[cfg(test)]
    pub(crate) fn try_write_session_if_owned(
        &self,
        meta: &SessionMetadata,
        token: &SessionWriteToken,
    ) -> std::io::Result<bool> {
        self.try_write_session_if_owned_when(meta, token, || true)
    }

    pub(crate) fn try_write_session_if_owned_when(
        &self,
        meta: &SessionMetadata,
        token: &SessionWriteToken,
        ready: impl FnOnce() -> bool,
    ) -> std::io::Result<bool> {
        self.with_session_write_lock(&meta.id, || {
            let path = self.session_record_path(&meta.id)?;
            let owns_write = {
                let revisions = self.session_writes.lock().unwrap();
                revisions
                    .get(&meta.id)
                    .is_some_and(|owner| token.session == meta.id && owner.owns(&token.write))
            };
            if !owns_write {
                return Ok(false);
            }
            let Some(mut latest) = self.try_read_revisioned_session(&meta.id)? else {
                return Ok(false);
            };
            // The caller's snapshot may precede a work-only API patch. The
            // attention token protects the tuple, while these final persisted
            // checks prevent a stale or unrelated clear from inheriting it.
            if meta
                .provenance
                .attention_source
                .as_ref()
                .is_some_and(|source| {
                    latest.metadata.provenance.attention_source.as_ref() != Some(source)
                })
                || meta
                    .provenance
                    .attention_origin
                    .as_ref()
                    .is_some_and(|origin| {
                        latest.metadata.provenance.attention_origin.as_ref() != Some(origin)
                    })
                || meta
                    .provenance
                    .attention_confidence
                    .is_some_and(|confidence| {
                        latest.metadata.provenance.attention_confidence != Some(confidence)
                    })
                || (meta.attention_origin() == "native_codex"
                    && latest.metadata.lifecycle != "alive")
            {
                return Ok(false);
            }
            latest.metadata.observed_status = meta.observed_status.clone();
            latest.metadata.attention = meta.attention.clone();
            latest.metadata.needs_user_input = meta.needs_user_input;
            latest.metadata.detected_question = meta.detected_question.clone();
            latest.metadata.suggested_options = meta.suggested_options.clone();
            latest.metadata.last_activity = meta.last_activity.clone();
            latest.metadata.provenance.attention_updated_at =
                Some(crate::workspace_runtime::iso_now());
            latest.revision = latest.revision.next()?;
            let json = serde_json::to_string_pretty(&latest)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
            let staged = atomic_write::stage(&path, json.as_bytes())?;
            // Recheck the monotonic observation deadline after serialization
            // and staging I/O, immediately before the atomic replacement.
            if !ready() {
                return Ok(false);
            }
            atomic_write::publish(staged, &path, || {
                let _ = self.accept_session_write(&meta.id);
            })?;
            Ok(true)
        })
    }

    fn write_session_file(
        &self,
        meta: &SessionMetadata,
    ) -> std::io::Result<Option<SessionWriteToken>> {
        fs::create_dir_all(self.session_records_dir()?)?;
        let path = self.session_record_path(&meta.id)?;
        let json = self.prepare_session_replacement(meta)?;
        let staged = atomic_write::stage(&path, json.as_bytes())?;
        let mut token = None;
        atomic_write::publish(staged, &path, || {
            token = self.accept_session_write(&meta.id);
            self.accept_summary_write(&meta.id);
        })?;
        Ok(token)
    }

    #[cfg(test)]
    pub fn write_session(&self, meta: &SessionMetadata) {
        if let Err(e) = self.try_write_session(meta) {
            warn!(error_kind = ?e.kind(), "failed to write session");
        }
    }

    /// True when a metadata file for this session is present on disk — even
    /// one that no longer parses. Cleanup paths must treat a corrupt-but-
    /// present session as existing, or it becomes undeletable.
    pub fn session_file_exists(&self, id: &str) -> std::io::Result<bool> {
        let path = self.session_record_path(id)?;
        Ok(path.exists() || corrupt_session_path(&path).exists())
    }

    pub fn delete_session(&self, id: &str) -> std::io::Result<()> {
        self.delete_session_using(id, |paths| {
            for path in paths {
                match fs::remove_file(path) {
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        })
    }

    pub(crate) fn delete_session_using(
        &self,
        id: &str,
        remove_files: impl FnOnce([PathBuf; 2]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.with_session_write_lock(id, || {
            let path = self.session_record_path(id)?;
            {
                let mut revisions = self.session_writes.lock().unwrap();
                if let Some(owner) = revisions.get_mut(id) {
                    owner.accepted_write();
                }
            }
            remove_files([path.clone(), corrupt_session_path(&path)])?;
            self.session_writes.lock().unwrap().remove(id);
            self.summary_writes.lock().unwrap().remove(id);
            Ok(())
        })
    }

    pub fn delete_events(&self, id: &str) -> std::io::Result<()> {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        let ndjson_path = self.events_dir().join(format!("{}.ndjson", id));
        let terminal_path = self.terminal_output_path(id);
        let terminal_size_path = self.terminal_size_path(id);

        if let Err(e) = fs::remove_file(&ndjson_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
        }
        if let Err(e) = fs::remove_file(&terminal_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
        }
        if let Err(e) = fs::remove_file(&terminal_size_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e);
            }
        }
        self.discard_session_event_cache(id);
        Ok(())
    }

    pub(crate) fn discard_session_event_cache(&self, id: &str) {
        self.summary_checkpoints.lock().unwrap().remove(id);
    }

    pub fn clear_last_active_session_if_matches(&self, id: &str) -> std::io::Result<()> {
        let edit = self.edit_workspace_memory()?;
        let Some(mut memory) = edit.read()? else {
            return Ok(());
        };
        if memory.last_active_session_id.as_deref() == Some(id) {
            memory.last_active_session_id = None;
            memory.last_active_at = None;
            edit.write(&memory)?;
        }
        Ok(())
    }

    pub fn read_events(&self, id: &str) -> Vec<Event> {
        let path = self.events_dir().join(format!("{}.ndjson", id));
        let data = match fs::read_to_string(&path) {
            Ok(d) => d,
            Err(_) => return vec![],
        };
        data.lines()
            .filter_map(|line| serde_json::from_str::<Event>(line).ok())
            .collect()
    }

    pub(crate) fn session_reader(&self) -> Arc<session_reader::SessionReader> {
        self.session_reader.clone()
    }

    pub fn read_session(&self, id: &str) -> Option<SessionMetadata> {
        self.session_reader.read(id)
    }

    /// An error means the owner is unknown, so live attention must not be cleared.
    pub(crate) fn attention_is_user_owned(&self, id: &str) -> std::io::Result<bool> {
        let record = self.session_reader.try_read(id)?;
        Ok(record.is_some_and(|meta| meta.attention_source() == "user"))
    }

    pub fn append_event(&self, id: &str, event: &Event) {
        if let Err(error) = self.try_append_event(id, event) {
            warn!(error_kind = ?error.kind(), "failed to append event");
        }
    }

    pub(crate) fn try_append_event(&self, id: &str, event: &Event) -> std::io::Result<()> {
        let dir = self.events_dir();
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.ndjson", id));
        let cached_stamp = self
            .summary_checkpoints
            .lock()
            .unwrap()
            .get(id)
            .map(|entry| entry.stamp.clone());
        let before_append = cached_stamp
            .as_ref()
            .and_then(|_| Self::event_file_stamp(&path).ok());
        let json = serde_json::to_string(event).map_err(std::io::Error::other)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{json}")?;
        #[cfg(test)]
        if let Some(hook) = self.after_event_write.lock().unwrap().as_ref() {
            hook(&path);
        }
        self.update_summary_checkpoint_cache_after_append(
            id,
            event,
            cached_stamp,
            before_append,
            u64::try_from(json.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            &path,
        );
        Ok(())
    }

    fn event_file_stamp(path: &Path) -> std::io::Result<Option<EventFileStamp>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(Some(EventFileStamp {
                len: metadata.len(),
                modified: metadata.modified().ok(),
            })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn update_summary_checkpoint_cache_after_append(
        &self,
        id: &str,
        event: &Event,
        cached_stamp: Option<Option<EventFileStamp>>,
        before_append: Option<Option<EventFileStamp>>,
        appended_bytes: u64,
        path: &Path,
    ) {
        let Ok(after_append) = Self::event_file_stamp(path) else {
            self.summary_checkpoints.lock().unwrap().remove(id);
            return;
        };
        let append_was_internal_only = match (&before_append, &after_append) {
            (Some(Some(before)), Some(after)) => {
                after.len == before.len.saturating_add(appended_bytes)
            }
            (Some(None), Some(after)) => after.len == appended_bytes,
            _ => false,
        };
        let checkpoint = event
            .summary
            .as_ref()
            .filter(|_| event.source.is_some())
            .cloned();
        let mut cache = self.summary_checkpoints.lock().unwrap();
        if cached_stamp == before_append && append_was_internal_only {
            if let Some(latest) = checkpoint {
                cache.insert(
                    id.to_string(),
                    SummaryCheckpointCacheEntry {
                        stamp: after_append,
                        latest: Some(latest),
                    },
                );
            } else if let Some(entry) = cache.get_mut(id) {
                entry.stamp = after_append;
            }
        } else {
            cache.remove(id);
        }
    }

    fn scan_latest_summary_checkpoint(
        &self,
        id: &str,
    ) -> (Option<String>, Option<Option<EventFileStamp>>) {
        let path = self.events_dir().join(format!("{}.ndjson", id));
        for _ in 0..2 {
            let Ok(before) = Self::event_file_stamp(&path) else {
                return (None, None);
            };
            let latest = self.read_events(id).into_iter().rev().find_map(|event| {
                match (event.summary, event.source) {
                    (Some(summary), Some(_)) => Some(summary),
                    _ => None,
                }
            });
            let Ok(after) = Self::event_file_stamp(&path) else {
                return (latest, None);
            };
            if before == after {
                return (latest, Some(after));
            }
        }
        let latest = self.read_events(id).into_iter().rev().find_map(|event| {
            match (event.summary, event.source) {
                (Some(summary), Some(_)) => Some(summary),
                _ => None,
            }
        });
        (latest, None)
    }

    fn latest_summary_checkpoint(&self, id: &str) -> Option<String> {
        let path = self.events_dir().join(format!("{}.ndjson", id));
        if let Ok(stamp) = Self::event_file_stamp(&path) {
            let cache = self.summary_checkpoints.lock().unwrap();
            if let Some(entry) = cache.get(id).filter(|entry| entry.stamp == stamp) {
                return entry.latest.clone();
            }
        }

        let (latest, stable_stamp) = self.scan_latest_summary_checkpoint(id);
        let mut cache = self.summary_checkpoints.lock().unwrap();
        if let Some(stamp) = stable_stamp {
            cache.insert(
                id.to_string(),
                SummaryCheckpointCacheEntry {
                    stamp,
                    latest: latest.clone(),
                },
            );
        } else {
            cache.remove(id);
        }
        latest
    }

    fn summary_checkpoint(&self, id: &str, incoming: Option<&str>) -> Option<String> {
        let incoming = incoming.filter(|summary| !summary.trim().is_empty())?;
        let latest = self.latest_summary_checkpoint(id);
        (latest.as_deref() != Some(incoming)).then(|| incoming.to_string())
    }

    pub fn persist_provider_context(
        &self,
        id: &str,
        provider: &crate::providers::ProviderObservation,
    ) {
        if self
            .mutate_session(id, session_transactions::WriteScope::NONE, |meta| {
                internal_mutations::apply_provider(meta, provider);
                Ok(())
            })
            .is_err()
        {
            warn!("failed to persist provider context");
        }
    }

    pub fn merge_harness_session_report(
        &self,
        id: &str,
        report: &HarnessSessionReport,
        timestamp: &str,
    ) -> HarnessSessionMergeResult {
        self.merge_harness_session_report_with_identity_replacement(id, report, timestamp, false)
    }

    pub fn merge_harness_session_report_with_identity_replacement(
        &self,
        id: &str,
        report: &HarnessSessionReport,
        timestamp: &str,
        allow_codex_identity_replacement: bool,
    ) -> HarnessSessionMergeResult {
        self.merge_harness_session_identity(id, report, timestamp, allow_codex_identity_replacement)
            .result
    }

    pub(crate) fn merge_harness_session_identity(
        &self,
        id: &str,
        report: &HarnessSessionReport,
        timestamp: &str,
        allow_codex_identity_replacement: bool,
    ) -> HarnessSessionMerge {
        if !valid_harness_session_report(report) {
            return HarnessSessionMerge::status(HarnessSessionMergeResult::Invalid);
        }

        let mut disposition = HarnessSessionMergeResult::Accepted;
        let result =
            self.mutate_session_optional(id, session_transactions::WriteScope::NONE, |meta| {
                let decision = internal_mutations::apply_harness_report(
                    meta,
                    report,
                    timestamp,
                    allow_codex_identity_replacement,
                )?;
                if let internal_mutations::Disposition::HarnessReport(result) = decision.disposition
                {
                    disposition = result;
                }
                Ok(decision.scope.is_some())
            });
        let meta = match result {
            Ok(Some(record)) => record.metadata,
            Ok(None) => return HarnessSessionMerge::status(disposition),
            Err(session_transactions::SessionTransactionError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                return HarnessSessionMerge::status(HarnessSessionMergeResult::NotFound)
            }
            Err(_) => return HarnessSessionMerge::status(HarnessSessionMergeResult::PersistFailed),
        };
        if disposition != HarnessSessionMergeResult::IgnoredUnchanged {
            self.append_identity_event(&meta, report.confidence, timestamp);
        }
        HarnessSessionMerge {
            result: disposition,
            identity: Some(HarnessSessionIdentity::read(&meta)),
        }
    }

    /// Writes a deterministic attention signal (e.g. from a Claude Code `Notification`
    /// hook, or a debug injection). Priority-gated through
    /// [`source_priority::can_overwrite`]: it cannot clobber `user` metadata, and a
    /// `debug`-sourced write additionally cannot clobber `agent`/`codex_hook`
    /// metadata (the
    /// other hook-verified, high-confidence tier) — debug injection is meant for
    /// exercising convergence on otherwise-quiet sessions, not for overwriting a live
    /// coding agent's real signal. Every other source pair overwrites unconditionally,
    /// including a prior write from the same source, since consecutive reports from an
    /// authoritative source are turn boundaries that must apply immediately (e.g.
    /// `working` -> `waiting_for_input` as soon as the model finishes), not gated
    /// behind a staleness window.
    #[cfg(test)]
    pub fn merge_agent_attention_signal_with_plan(
        &self,
        id: &str,
        status: &str,
        message: Option<&str>,
        plan_path: &PlanPathUpdate,
        timestamp: &str,
        source: &str,
        confidence: f64,
        activate_work_hook: bool,
    ) -> AttentionMergeResult {
        self.merge_agent_attention_with_plan_effect(
            id,
            status,
            message,
            plan_path,
            timestamp,
            source,
            confidence,
            activate_work_hook,
        )
        .0
    }

    /// Return whether the accepted merge changed the stored plan reference.
    pub(crate) fn merge_agent_attention_with_plan_effect(
        &self,
        id: &str,
        status: &str,
        message: Option<&str>,
        plan_path: &PlanPathUpdate,
        timestamp: &str,
        source: &str,
        confidence: f64,
        activate_work_hook: bool,
    ) -> (AttentionMergeResult, bool) {
        use session_transactions::SessionTransactionError;
        let report = attention_mutations::AgentAttention {
            status: status.into(),
            message: message.map(str::to_owned),
            plan_path: plan_path.clone(),
            timestamp: timestamp.into(),
            source: source.into(),
            confidence,
            activate_work_hook,
        };
        let intent = attention_mutations::AttentionMutation::Agent(report.clone());
        let mut checkpoint_written = false;
        let mut effect = attention_mutations::AttentionEffect::None;
        let result = self.mutate_session_decided_before_replace(
            id,
            |meta| {
                let (scope, applied) = intent.apply(meta);
                effect = applied;
                Ok(scope)
            },
            |meta| {
                if let Some(checkpoint) = self.summary_checkpoint(id, message) {
                    self.try_append_event(id, &report.event(&meta.status, Some(checkpoint)))?;
                    checkpoint_written = true;
                }
                Ok(())
            },
        );
        let meta = match result {
            Ok(Some(record)) => record.metadata,
            Ok(None) => return (AttentionMergeResult::Ignored, false),
            Err(SessionTransactionError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                return (AttentionMergeResult::NotFound, false)
            }
            Err(_) => {
                warn!("failed to persist attention signal");
                return (AttentionMergeResult::PersistFailed, false);
            }
        };

        if !checkpoint_written {
            self.append_event(id, &report.event(&meta.status, None));
        }

        let plan_changed = matches!(
            effect,
            attention_mutations::AttentionEffect::Agent { plan_changed: true }
        );
        (AttentionMergeResult::Accepted, plan_changed)
    }

    /// SQL saves the record first, so here a lost event cannot undo the write.
    pub(crate) fn append_agent_attention_event(
        &self,
        id: &str,
        status: &str,
        report: &attention_mutations::AgentAttention,
    ) {
        let checkpoint = self.summary_checkpoint(id, report.message.as_deref());
        self.append_event(id, &report.event(status, checkpoint));
    }

    /// Applies the initial Claude/Copilot prompt wait without changing
    /// descriptive metadata, summaries, workflow evidence, or activity time.
    /// A user-owned attention tuple remains authoritative as a whole.
    #[cfg(test)]
    pub fn merge_prompt_authority_wait(&self, id: &str) -> AttentionMergeResult {
        match self.merge_prompt_authority_wait_record(id) {
            Ok(_) => AttentionMergeResult::Accepted,
            Err(result) => result,
        }
    }

    /// Return the committed record for live publication; None preserves a
    /// user-owned tuple without advancing its ownership or provenance clock.
    pub(crate) fn merge_prompt_authority_wait_record(
        &self,
        id: &str,
    ) -> Result<Option<session_transactions::RevisionedSession>, AttentionMergeResult> {
        self.merge_prompt_authority_status_record(id, attention_mutations::PromptStatus::Wait)
    }

    /// An authenticated submission or matched elicitation clear changes attention only. Preserve
    /// user ownership and all independent work/summary/evidence fields.
    pub(crate) fn merge_prompt_authority_work_record(
        &self,
        id: &str,
    ) -> Result<Option<session_transactions::RevisionedSession>, AttentionMergeResult> {
        self.merge_prompt_authority_status_record(id, attention_mutations::PromptStatus::Work)
    }

    pub(crate) fn merge_prompt_authority_idle_record(
        &self,
        id: &str,
    ) -> Result<Option<session_transactions::RevisionedSession>, AttentionMergeResult> {
        self.merge_prompt_authority_status_record(id, attention_mutations::PromptStatus::Idle)
    }

    pub(crate) fn merge_prompt_authority_status_record(
        &self,
        id: &str,
        status: attention_mutations::PromptStatus,
    ) -> Result<Option<session_transactions::RevisionedSession>, AttentionMergeResult> {
        self.apply_prompt_mutation(id, attention_mutations::AttentionMutation::Prompt(status))
    }

    fn apply_prompt_mutation(
        &self,
        id: &str,
        intent: attention_mutations::AttentionMutation,
    ) -> Result<Option<session_transactions::RevisionedSession>, AttentionMergeResult> {
        match self.apply_attention(id, || intent) {
            Ok((record, _)) => Ok(record),
            Err(session_transactions::SessionTransactionError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                Err(AttentionMergeResult::NotFound)
            }
            Err(_) => Err(AttentionMergeResult::PersistFailed),
        }
    }

    pub fn clear_prompt_authority_tuple(&self, id: &str) -> AttentionMergeResult {
        match self.apply_prompt_mutation(id, attention_mutations::AttentionMutation::ClearPrompt) {
            Ok(_) => AttentionMergeResult::Accepted,
            Err(result) => result,
        }
    }

    pub fn retire_prompt_authority_native_id(&self, id: &str) -> AttentionMergeResult {
        match self.apply_prompt_mutation(
            id,
            attention_mutations::AttentionMutation::RetirePromptIdentity,
        ) {
            Ok(Some(_)) => AttentionMergeResult::Accepted,
            Ok(None) => AttentionMergeResult::Ignored,
            Err(result) => result,
        }
    }

    /// A harness clear is authoritative until it next reports a path. This
    /// prevents terminal-output fallback from immediately restoring it.
    pub fn plan_path_is_explicitly_cleared(&self, id: &str) -> bool {
        self.read_events(id)
            .into_iter()
            .rev()
            .find_map(|event| match event.event_type.as_str() {
                "session.plan_path_cleared" => Some(true),
                "session.plan_path_set" => Some(false),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// Returns `Err` when the merged metadata could not be persisted, so the
    /// caller does not treat the inference as landed (e.g. updating in-memory
    /// state to match a write that never happened).
    #[cfg(test)]
    pub fn merge_peon_inference_with_history(
        &self,
        id: &str,
        inf: &crate::peon::PeonInference,
        timestamp: &str,
        provider: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
    ) -> std::io::Result<PeonMergeOutcome> {
        self.merge_peon_inference_with_history_policy_scoped(
            id,
            inf,
            timestamp,
            provider,
            history_summary,
            PeonAttentionPolicy::Infer,
        )
        .map(|(outcome, _)| outcome)
    }

    /// Returns whether the committed inference accepted the attention scope.
    /// The flag remains true for an identical attention write, which still
    /// revokes the prior attention owner; timestamps cannot express that.
    pub fn merge_peon_inference_with_history_policy_scoped(
        &self,
        id: &str,
        inf: &crate::peon::PeonInference,
        timestamp: &str,
        provider: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        policy: PeonAttentionPolicy<'_>,
    ) -> std::io::Result<(PeonMergeOutcome, bool)> {
        self.merge_peon_inference_inner(id, inf, timestamp, provider, history_summary, policy)
    }

    #[cfg(test)]
    pub fn merge_peon_inference(
        &self,
        id: &str,
        inf: &crate::peon::PeonInference,
        timestamp: &str,
        provider: Option<&crate::providers::ProviderObservation>,
    ) -> std::io::Result<PeonMergeOutcome> {
        self.merge_peon_inference_inner(
            id,
            inf,
            timestamp,
            provider,
            inf.summary.as_deref(),
            PeonAttentionPolicy::Infer,
        )
        .map(|(outcome, _)| outcome)
    }

    fn merge_peon_inference_inner(
        &self,
        id: &str,
        inf: &crate::peon::PeonInference,
        timestamp: &str,
        provider: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        policy: PeonAttentionPolicy<'_>,
    ) -> std::io::Result<(PeonMergeOutcome, bool)> {
        let peon_harness_session_report =
            inf.harness_session_id
                .as_ref()
                .map(|sid| HarnessSessionReport {
                    harness_session_id: sid.clone(),
                    source: "peon".into(),
                    confidence: inf.confidence.min(0.50),
                });
        let mut permanent_hold = false;
        let mut attention_written = false;
        let result = self.mutate_session_decided(id, |meta| {
            let decision = internal_mutations::apply_peon(
                meta,
                inf,
                timestamp,
                provider,
                history_summary,
                policy,
            )?;
            if let internal_mutations::Disposition::PeonSkipped {
                permanent_hold: hold,
            } = decision.disposition
            {
                permanent_hold = hold;
            }
            attention_written = decision.scope.is_some_and(|scope| scope.attention);
            Ok(decision.scope)
        });
        let meta = match result {
            Ok(Some(record)) => record.metadata,
            Ok(None) => {
                return Ok((
                    PeonMergeOutcome::SkippedHigherPriority { permanent_hold },
                    false,
                ))
            }
            Err(session_transactions::SessionTransactionError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                return Ok((PeonMergeOutcome::Applied, false))
            }
            Err(error) => return Err(std::io::Error::other(error)),
        };

        self.append_peon_event(&meta, inf.confidence, history_summary, timestamp);

        if let Some(report) = peon_harness_session_report {
            let _ = self.merge_harness_session_report(id, &report, timestamp);
        }
        Ok((PeonMergeOutcome::Applied, attention_written))
    }

    pub(crate) fn append_peon_event(
        &self,
        meta: &SessionMetadata,
        confidence: f64,
        history_summary: Option<&str>,
        timestamp: &str,
    ) {
        let checkpoint = self.summary_checkpoint(&meta.id, history_summary);
        self.append_event(
            &meta.id,
            &Event {
                event_type: "peon.inference".into(),
                timestamp: timestamp.to_string(),
                status: meta.status.clone(),
                observed_status: meta.observed_status.clone(),
                confidence: Some(confidence),
                source: checkpoint.as_ref().map(|_| "peon".to_string()),
                summary: checkpoint,
                recommendation_id: None,
            },
        );
    }

    pub(crate) fn append_identity_event(
        &self,
        meta: &SessionMetadata,
        confidence: f64,
        timestamp: &str,
    ) {
        self.append_event(
            &meta.id,
            &Event {
                event_type: "session.harness_session_captured".into(),
                timestamp: timestamp.to_string(),
                status: meta.status.clone(),
                observed_status: None,
                confidence: Some(confidence),
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
    }

    fn terminal_output_path(&self, id: &str) -> PathBuf {
        self.events_dir().join(format!("{}.terminal", id))
    }

    #[cfg(test)]
    pub fn append_terminal_output_records(&self, id: &str, records: &[TerminalOutputRecord]) {
        if records.is_empty() {
            return;
        }
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        #[cfg(test)]
        if let Some(hook) = self.before_terminal_output_write.lock().unwrap().as_ref() {
            hook(id);
        }
        append_terminal_output_records_unlocked(&self.root, id, records);
    }

    #[cfg(test)]
    pub fn read_terminal_output(&self, id: &str, max_lines: usize) -> Vec<TerminalOutputRecord> {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        read_terminal_output_unlocked(&self.root, id, max_lines)
    }

    #[cfg(test)]
    pub fn trim_terminal_output(&self, id: &str, max_lines: usize) {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        trim_terminal_output_unlocked(&self.root, id, max_lines);
    }

    fn terminal_size_path(&self, id: &str) -> PathBuf {
        terminal_size_path_for(&self.root, id)
    }

    /// Records the PTY's last known size for a session. Written at the
    /// terminal-status transition (the authoritative final size for replay)
    /// and, best-effort, on every live resize (`update_runtime_size` in
    /// `session_runtime.rs`) so a daemon restart mid-session still leaves a
    /// usable last-known size on disk for orphan reconciliation, which has
    /// no in-memory runtime to read a size from and never reaches the
    /// terminal-status transition itself.
    pub fn write_terminal_size(&self, id: &str, cols: u16, rows: u16) {
        if let Err(error) = self.try_write_terminal_size(id, cols, rows) {
            warn!(error_kind = ?error.kind(), "failed to write terminal size");
        }
    }

    pub(crate) fn try_write_terminal_size(
        &self,
        id: &str,
        cols: u16,
        rows: u16,
    ) -> std::io::Result<()> {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        fs::create_dir_all(self.events_dir())?;
        fs::write(self.terminal_size_path(id), format!("{cols}x{rows}"))
    }

    /// Reads back the size written by `write_terminal_size`. Returns `None`
    /// for sessions with no recorded size (legacy sessions from before this
    /// existed) and for any malformed or zero-valued content, so callers can
    /// treat both cases identically as "size unknown".
    pub fn read_terminal_size(&self, id: &str) -> Option<(u16, u16)> {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        read_terminal_size_unlocked(&self.root, id)
    }

    /// Removes the recorded terminal-size sidecar for a session, if present.
    /// Used by `resume_session` so a daemon crash before the resumed runtime
    /// reaches another terminal-status transition falls back to the
    /// documented fit-to-container replay instead of replaying the new run's
    /// output against the prior run's grid. Idempotent: a missing file is not
    /// an error. Only the `.terminal-size` file is removed — `.terminal` and
    /// `.ndjson` are untouched (use `delete_events` for full event cleanup).
    pub fn clear_terminal_size(&self, id: &str) {
        let lock = self.terminal_output_lock(id);
        let _guard = lock.lock().unwrap();
        if let Err(e) = fs::remove_file(self.terminal_size_path(id)) {
            if e.kind() != std::io::ErrorKind::NotFound {
                warn!(error_kind = ?e.kind(), "failed to clear terminal size");
            }
        }
    }
}

fn terminal_output_path_for(root: &Path, id: &str) -> PathBuf {
    root.join("events").join(format!("{}.terminal", id))
}

fn terminal_size_path_for(root: &Path, id: &str) -> PathBuf {
    root.join("events").join(format!("{}.terminal-size", id))
}

fn append_terminal_output_records_unlocked(
    root: &Path,
    id: &str,
    records: &[TerminalOutputRecord],
) {
    if records.is_empty() {
        return;
    }
    let events_dir = root.join("events");
    if let Err(e) = fs::create_dir_all(&events_dir) {
        warn!(error_kind = ?e.kind(), "failed to create events dir for terminal output");
        return;
    }
    let path = terminal_output_path_for(root, id);
    let existing_len = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let versioned = existing_len > 0 && terminal_output_is_versioned(&path);
    let file = match fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(f) => f,
        Err(e) => {
            warn!(error_kind = ?e.kind(), "failed to open terminal output file");
            return;
        }
    };
    // Coalesce the per-record text and delimiter writes, but publish the
    // batch before checking retention or allowing another session writer.
    let mut file = BufWriter::new(file);
    if existing_len == 0 {
        if file
            .write_all(format!("{TERMINAL_OUTPUT_FILE_MARKER}\n").as_bytes())
            .is_err()
        {
            warn!("failed to write terminal output marker");
            return;
        }
    }
    for record in records {
        let encoded = if versioned || existing_len == 0 {
            encode_terminal_output_record(record)
        } else {
            record.text().to_string()
        };
        if let Err(e) = file
            .write_all(encoded.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
        {
            warn!(error_kind = ?e.kind(), "failed to append terminal output");
            return;
        }
    }
    if let Err(e) = file.flush() {
        warn!(error_kind = ?e.kind(), "failed to flush terminal output");
        return;
    }
    // Inline trim once the file exceeds either budget. Bytes are checked
    // directly because a fixed bytes-per-line estimate cannot bound large
    // records; lines are counted with a bounded streaming read only once the
    // byte count is large enough to possibly hold > TERMINAL_OUTPUT_MAX_LINES.
    let len_hint = file.get_ref().metadata().ok().map(|m| m.len());
    drop(file);
    let content_len_hint = len_hint.map(|len| {
        if versioned || existing_len == 0 {
            len.saturating_sub(format!("{TERMINAL_OUTPUT_FILE_MARKER}\n").len() as u64)
        } else {
            len
        }
    });
    if content_len_hint.is_some_and(|len| len > TERMINAL_OUTPUT_MAX_BYTES)
        || (content_len_hint.is_none_or(|len| len > TERMINAL_OUTPUT_MAX_LINES as u64)
            && terminal_output_exceeds_line_limit(&path, TERMINAL_OUTPUT_MAX_LINES))
    {
        trim_terminal_output_unlocked(root, id, TERMINAL_OUTPUT_TRIM_TARGET_LINES);
    }
}

fn read_terminal_output_unlocked(
    root: &Path,
    id: &str,
    max_lines: usize,
) -> Vec<TerminalOutputRecord> {
    let path = terminal_output_path_for(root, id);
    read_terminal_output_tail(&path, max_lines, TERMINAL_OUTPUT_MAX_BYTES)
        .map(|tail| {
            let versioned = tail.versioned;
            tail.lines
                .into_iter()
                .map(|line| {
                    if versioned {
                        decode_terminal_output_record(&line)
                    } else {
                        TerminalOutputRecord::legacy(line)
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn trim_terminal_output_unlocked(root: &Path, id: &str, max_lines: usize) {
    let path = terminal_output_path_for(root, id);
    let Ok(tail) = read_terminal_output_tail(&path, max_lines, TERMINAL_OUTPUT_TRIM_TARGET_BYTES)
    else {
        return;
    };
    if !tail.discarded {
        return;
    }
    let content = tail
        .marker
        .into_iter()
        .chain(tail.physical)
        .flatten()
        .collect::<Vec<_>>();
    // Atomic replace, not an in-place rewrite: `fs::write` on the live
    // transcript would truncate it before the trimmed bytes land, so a
    // kill or ENOSPC mid-write would lose the session's replay history.
    match write_atomic_bytes(&path, &content) {
        Ok(_) => {}
        Err(e) => warn!(error_kind = ?e.kind(), "failed to trim terminal output"),
    }
}

fn read_terminal_size_unlocked(root: &Path, id: &str) -> Option<(u16, u16)> {
    let path = terminal_size_path_for(root, id);
    let content = fs::read_to_string(&path).ok()?;
    let (cols_str, rows_str) = content.trim().split_once('x')?;
    let cols: u16 = cols_str.parse().ok()?;
    let rows: u16 = rows_str.parse().ok()?;
    if cols == 0 || rows == 0 {
        return None;
    }
    Some((cols, rows))
}

struct TerminalOutputTail {
    lines: VecDeque<String>,
    physical: VecDeque<Vec<u8>>,
    marker: Option<Vec<u8>>,
    versioned: bool,
    discarded: bool,
}

fn read_terminal_output_tail(
    path: &Path,
    max_lines: usize,
    max_bytes: u64,
) -> std::io::Result<TerminalOutputTail> {
    let file = fs::File::open(path)?;
    let mut lines: VecDeque<String> = VecDeque::new();
    let mut retained_bytes = 0_u64;
    let mut discarded = false;

    let mut reader = BufReader::new(file);
    let mut physical: VecDeque<Vec<u8>> = VecDeque::new();
    let mut marker = None;
    let mut versioned = false;
    let mut first = true;
    loop {
        let mut bytes = Vec::new();
        if reader.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        if first {
            first = false;
            if bytes == format!("{TERMINAL_OUTPUT_FILE_MARKER}\n").as_bytes() {
                marker = Some(bytes);
                versioned = true;
                continue;
            }
        }
        let line =
            String::from_utf8_lossy(bytes.strip_suffix(b"\n").unwrap_or(&bytes)).into_owned();
        if max_lines == 0 {
            discarded = true;
            continue;
        }
        if lines.len() == max_lines {
            lines.pop_front().expect("non-empty at line limit");
            let removed_physical = physical.pop_front().expect("physical records stay aligned");
            retained_bytes -= removed_physical.len() as u64;
            discarded = true;
        }
        retained_bytes += bytes.len() as u64;
        lines.push_back(line);
        physical.push_back(bytes);
    }
    while retained_bytes > max_bytes {
        let Some(_) = lines.pop_front() else {
            break;
        };
        let removed_physical = physical.pop_front().expect("physical records stay aligned");
        retained_bytes -= removed_physical.len() as u64;
        discarded = true;
    }

    Ok(TerminalOutputTail {
        lines,
        physical,
        marker,
        versioned,
        discarded,
    })
}

fn terminal_output_is_versioned(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut first = Vec::new();
    BufReader::new(file)
        .read_until(b'\n', &mut first)
        .is_ok_and(|_| first == format!("{TERMINAL_OUTPUT_FILE_MARKER}\n").as_bytes())
}

fn terminal_output_exceeds_line_limit(path: &Path, max_lines: usize) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    // Scan without copying every record into a growing temporary line. The
    // larger read buffer amortizes filesystem reads for near-budget histories.
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut line = Vec::new();
    let count = match reader.read_until(b'\n', &mut line) {
        Ok(0) | Err(_) => return false,
        Ok(_) if line == format!("{TERMINAL_OUTPUT_FILE_MARKER}\n").as_bytes() => 0,
        Ok(_) => 1,
    };
    for _ in count..=max_lines {
        match reader.skip_until(b'\n') {
            Ok(0) => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn claude_native_unknown_is_an_explicit_attention_value() {
        assert_eq!(
            super::canonical_attention(Some("unknown")).as_deref(),
            Some("unknown")
        );
        assert_eq!(super::canonical_attention(None), None);
    }

    use super::*;

    #[test]
    fn conditional_attention_write_checks_freshness_after_staging_before_commit() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "freshness",
            "native",
            "/tmp",
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.attention = Some("needs_you".into());
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        meta.attention = Some("working".into());
        let stages = || {
            std::fs::read_dir(store.sessions_dir())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".orkworks-write-")
                })
                .count()
        };
        assert!(!store
            .try_write_session_if_owned_when(&meta, &token, || {
                assert_eq!(stages(), 1);
                false
            })
            .unwrap());
        assert_eq!(
            store
                .read_session("freshness")
                .unwrap()
                .attention
                .as_deref(),
            Some("needs_you")
        );
        assert_eq!(stages(), 0);
        assert!(store
            .try_write_session_if_owned_when(&meta, &token, || true)
            .unwrap());
    }

    #[test]
    fn legacy_label_provenance_is_not_automatic_for_native_replacement() {
        assert!(!LabelSource::Legacy.is_automatic());
        assert!(LabelSource::Placeholder.is_automatic());
        assert!(LabelSource::Peon.is_automatic());
    }

    fn peon_inference_with_summary(
        summary: Option<&str>,
        confidence: f64,
    ) -> crate::peon::PeonInference {
        crate::peon::PeonInference {
            observed_status: None,
            phase: None,
            summary: summary.map(str::to_string),
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        }
    }

    #[test]
    fn terminal_output_limits_match_persistence_contract() {
        assert_eq!(TERMINAL_OUTPUT_MAX_LINES, 1_000);
        assert_eq!(TERMINAL_OUTPUT_MAX_BYTES, 1 * 1024 * 1024);
        assert_eq!(TERMINAL_OUTPUT_TRIM_TARGET_BYTES, 768 * 1024);
    }

    #[test]
    fn event_replays_recommendation_id_and_accepts_legacy_events_without_it() {
        let event: Event = serde_json::from_value(serde_json::json!({
            "type": "taskmaster_fix_requested",
            "timestamp": "2026-09-07T10:00:00Z",
            "status": "working",
            "observedStatus": "working",
            "confidence": null,
            "summary": "Fix requested",
            "source": "user",
            "recommendationId": "recommendation-1"
        }))
        .unwrap();
        assert_eq!(event.recommendation_id.as_deref(), Some("recommendation-1"));

        let legacy: Event = serde_json::from_value(serde_json::json!({
            "type": "session.status",
            "timestamp": "2026-09-07T10:00:00Z",
            "status": "working",
            "observedStatus": null,
            "confidence": null
        }))
        .unwrap();
        assert_eq!(legacy.recommendation_id, None);
    }

    #[test]
    fn identical_store_write_revokes_conditional_attention_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("owner-identical");
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.metadata_source = "codex_hook".into();
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        store.try_write_session(&meta).unwrap();
        let mut clear = meta.clone();
        clear.observed_status = Some("working".into());
        clear.attention = Some("working".into());
        assert!(!store.try_write_session_if_owned(&clear, &token).unwrap());
        assert_eq!(
            store.read_session(&meta.id).unwrap().attention.as_deref(),
            Some("needs_you")
        );
    }

    #[test]
    fn session_file_io_does_not_hold_the_global_write_owner_lock() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(MetadataStore::new(dir.path()));
        let meta = test_metadata("owner-map-lock-is-short");
        let path = store.sessions_dir().join(format!("{}.json", meta.id));
        let owner_map = store.session_writes.lock().unwrap();
        let writer_store = store.clone();
        let writer = std::thread::spawn(move || writer_store.try_write_session(&meta));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !path.exists() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        let file_was_written_before_owner_map_unlock = path.exists();
        drop(owner_map);
        writer.join().unwrap().unwrap();

        assert!(
            file_was_written_before_owner_map_unlock,
            "session file I/O must not wait behind the store-wide owner map lock"
        );
    }

    #[test]
    fn different_sessions_do_not_share_their_write_lane() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(MetadataStore::new(dir.path()));
        let blocked_lane = store.session_write_lock("another-session");
        let blocked_guard = blocked_lane.lock().unwrap();
        let meta = test_metadata("independent-session");
        let path = store.sessions_dir().join(format!("{}.json", meta.id));
        let writer_store = store.clone();
        let writer = std::thread::spawn(move || writer_store.try_write_session(&meta));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !path.exists() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        let wrote_while_other_session_was_locked = path.exists();
        drop(blocked_guard);
        writer.join().unwrap().unwrap();

        assert!(
            wrote_while_other_session_was_locked,
            "unrelated session writes must use independent per-session locks"
        );
    }

    #[test]
    fn same_session_write_waits_for_its_existing_lane() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(MetadataStore::new(dir.path()));
        let meta = test_metadata("same-session-lane");
        let path = store.sessions_dir().join(format!("{}.json", meta.id));
        let lane = store.session_write_lock(&meta.id);
        let guard = lane.lock().unwrap();
        let writer_store = store.clone();
        let writer = std::thread::spawn(move || writer_store.try_write_session(&meta));

        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!path.exists(), "same-session write passed its lane owner");
        drop(guard);
        writer.join().unwrap().unwrap();
        assert!(path.exists());
    }

    #[test]
    fn user_source_write_revokes_conditional_attention_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("owner-user");
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        meta.metadata_source = "user".into();
        store.try_write_session(&meta).unwrap();
        let mut stale = meta.clone();
        stale.metadata_source = "codex_hook".into();
        assert!(!store.try_write_session_if_owned(&stale, &token).unwrap());
        assert_eq!(
            store.read_session(&meta.id).unwrap().metadata_source,
            "user"
        );
    }

    #[test]
    fn failed_conditional_write_keeps_original_ownership_retryable() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("owner-retry");
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        // Temporarily obstruct the record itself: a file in place of the
        // parent directory is reported as NotFound on Windows.
        let path = store.sessions_dir().join(format!("{}.json", meta.id));
        let moved = dir.path().join("held-session.json");
        fs::rename(&path, &moved).unwrap();
        fs::create_dir(&path).unwrap();
        meta.attention = Some("working".into());
        assert!(store.try_write_session_if_owned(&meta, &token).is_err());
        fs::remove_dir(&path).unwrap();
        fs::rename(moved, path).unwrap();
        assert!(store.try_write_session_if_owned(&meta, &token).unwrap());
        assert!(!store.try_write_session_if_owned(&meta, &token).unwrap());
        assert_eq!(
            store.read_session(&meta.id).unwrap().attention.as_deref(),
            Some("working")
        );
    }

    #[test]
    fn replacement_store_and_deleted_session_reject_old_owner() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("owner-reset");
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        let replacement = MetadataStore::new(dir.path());
        replacement.try_write_session(&meta).unwrap();
        assert!(!replacement
            .try_write_session_if_owned(&meta, &token)
            .unwrap());
        store.delete_session(&meta.id).unwrap();
        assert!(!store.session_writes.lock().unwrap().contains_key(&meta.id));
        assert!(!store.try_write_session_if_owned(&meta, &token).unwrap());
        store.try_write_session(&meta).unwrap();
        assert!(!store.try_write_session_if_owned(&meta, &token).unwrap());
    }

    #[test]
    fn failed_session_delete_keeps_invalidated_owner_until_retry_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("owner-delete-retry");
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        let path = store.sessions_dir().join(format!("{}.json", meta.id));
        let moved = dir.path().join("held-session.json");
        fs::rename(&path, &moved).unwrap();
        fs::create_dir(&path).unwrap();

        assert!(store.delete_session(&meta.id).is_err());
        assert!(store.session_writes.lock().unwrap().contains_key(&meta.id));
        assert!(!store.try_write_session_if_owned(&meta, &token).unwrap());

        fs::remove_dir(&path).unwrap();
        fs::rename(moved, path).unwrap();
        store.delete_session(&meta.id).unwrap();
        assert!(!store.session_writes.lock().unwrap().contains_key(&meta.id));
    }

    #[test]
    fn write_and_read_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: "test-1".into(),
            label: "Test".into(),
            label_source: LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp".into(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: "/tmp".into(),
            status: "running".into(),
            work_phase: "implementation".into(),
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
            repo_root: Some("/tmp".into()),
            branch: Some("main".into()),
            dirty: Some(false),
            changed_files: Some(0),
            is_worktree: Some(false),
            resume: None,
            resume_options: vec![],
            harness_session_id_source: None,
            harness_session_id_confidence: None,
            harness_session_id_captured_at: None,
            resumed_from: None,
            continuation_lineage: None,
            last_user_input: None,
        };
        store.write_session(&meta);
        let read = store.read_session("test-1").unwrap();
        assert_eq!(read.status, "running");
    }

    #[test]
    fn append_and_read_events() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_event(
            "test-2",
            &Event {
                event_type: "session.created".into(),
                timestamp: "now".into(),
                status: "creating".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        store.append_event(
            "test-2",
            &Event {
                event_type: "session.status".into(),
                timestamp: "later".into(),
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        let path = store.events_dir().join("test-2.ndjson");
        let contents = fs::read_to_string(&path).unwrap();
        assert_eq!(contents.lines().count(), 2);
        let first: serde_json::Value =
            serde_json::from_str(contents.lines().next().unwrap()).unwrap();
        assert!(first.get("summary").is_none());
        assert!(first.get("source").is_none());
    }

    #[test]
    fn read_events_returns_deserialized_events() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_event(
            "test-3",
            &Event {
                event_type: "session.created".into(),
                timestamp: "t1".into(),
                status: "creating".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        store.append_event(
            "test-3",
            &Event {
                event_type: "session.status".into(),
                timestamp: "t2".into(),
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        let events = store.read_events("test-3");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_type, "session.created");
        assert_eq!(events[1].status, "running");
    }

    #[test]
    fn read_events_accepts_legacy_records_without_checkpoint_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        fs::create_dir_all(store.events_dir()).unwrap();
        fs::write(
            store.events_dir().join("legacy.ndjson"),
            r#"{"type":"session.status","timestamp":"t1","status":"running","observedStatus":null,"confidence":null}
"#,
        )
        .unwrap();

        let events = store.read_events("legacy");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].summary, None);
        assert_eq!(events[0].source, None);
    }

    #[test]
    fn peon_summary_checkpoints_dedupe_consecutive_text_and_preserve_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("peon-checkpoints"));

        for (timestamp, summary, confidence) in [
            ("t1", "  A  ", 0.81),
            ("t2", "  A  ", 0.82),
            ("t3", "B", 0.83),
            ("t4", "  A  ", 0.84),
        ] {
            store
                .merge_peon_inference(
                    "peon-checkpoints",
                    &peon_inference_with_summary(Some(summary), confidence),
                    timestamp,
                    None,
                )
                .unwrap();
        }

        let checkpoints: Vec<_> = store
            .read_events("peon-checkpoints")
            .into_iter()
            .filter(|event| event.summary.is_some())
            .collect();
        assert_eq!(checkpoints.len(), 3);
        assert_eq!(checkpoints[0].summary.as_deref(), Some("  A  "));
        assert_eq!(checkpoints[1].summary.as_deref(), Some("B"));
        assert_eq!(checkpoints[2].summary.as_deref(), Some("  A  "));
        assert!(checkpoints
            .iter()
            .all(|event| event.source.as_deref() == Some("peon")));
        assert_eq!(checkpoints[0].confidence, Some(0.81));
        assert_eq!(checkpoints[1].confidence, Some(0.83));
        assert_eq!(checkpoints[2].confidence, Some(0.84));
    }

    #[test]
    fn merge_peon_inference_uses_only_the_classified_history_summary() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("grounded-summary"));
        let inference = peon_inference_with_summary(Some("Session appears stuck"), 0.7);

        store
            .merge_peon_inference_with_history("grounded-summary", &inference, "t1", None, None)
            .unwrap();

        let meta = store.read_session("grounded-summary").unwrap();
        assert_eq!(meta.summary, None);
        assert!(store
            .read_events("grounded-summary")
            .iter()
            .all(|event| event.summary.is_none()));
    }

    #[test]
    fn merge_peon_inference_does_not_bump_last_activity_when_situation_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "peon-unchanged-situation";
        store.write_session(&test_metadata(id));

        store
            .merge_peon_inference(
                id,
                &peon_inference_with_summary(Some("Same"), 0.8),
                "t1",
                None,
            )
            .unwrap();
        let after_first = store.read_session(id).unwrap();
        assert_eq!(after_first.last_activity, "t1");
        assert_eq!(after_first.peon_last_inference.as_deref(), Some("t1"));

        // Peon reruns (e.g. on non-substantive TUI redraw output) and reaches
        // the same conclusion. This must not count as new activity.
        store
            .merge_peon_inference(
                id,
                &peon_inference_with_summary(Some("Same"), 0.9),
                "t2",
                None,
            )
            .unwrap();
        let after_second = store.read_session(id).unwrap();
        assert_eq!(
            after_second.last_activity, "t1",
            "last_activity should not advance when the inference produced no new signal"
        );
        assert_eq!(
            after_second.peon_last_inference.as_deref(),
            Some("t2"),
            "peon_last_inference should still record that Peon looked again"
        );

        // A genuinely new conclusion still advances last_activity.
        store
            .merge_peon_inference(
                id,
                &peon_inference_with_summary(Some("Different"), 0.9),
                "t3",
                None,
            )
            .unwrap();
        let after_third = store.read_session(id).unwrap();
        assert_eq!(after_third.last_activity, "t3");
    }

    #[test]
    fn peon_nonprompt_clears_legacy_prompt_fields_with_nonwaiting_status() {
        for (stored_status, incoming_status) in [
            ("working", None),
            ("blocked", None),
            ("blocked", Some("working")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let id = "legacy-peon-prompt-fields";
            let mut meta = test_metadata(id);
            meta.harness = "opencode".into();
            meta.metadata_source = "peon".into();
            meta.observed_status = Some(stored_status.into());
            meta.attention = Some("needs_you".into());
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Old chat question?".into());
            meta.suggested_options = Some(vec!["Old option".into()]);
            store.write_session(&meta);
            let mut inference = peon_inference_with_summary(Some("Fresh summary"), 0.8);
            inference.observed_status = incoming_status.map(str::to_string);
            let (outcome, _) = store
                .merge_peon_inference_with_history_policy_scoped(
                    id,
                    &inference,
                    "later",
                    None,
                    Some("Fresh summary"),
                    PeonAttentionPolicy::NonPrompt,
                )
                .unwrap();
            assert_eq!(outcome, PeonMergeOutcome::Applied);
            let stored = store.read_session(id).unwrap();
            assert_eq!(stored.observed_status.as_deref(), Some(stored_status));
            assert_ne!(stored.attention.as_deref(), Some("needs_you"));
            assert_eq!(stored.needs_user_input, None);
            assert_eq!(stored.detected_question, None);
            assert_eq!(stored.suggested_options, None);
        }
    }

    #[test]
    fn peon_nonprompt_clears_prompt_fields_inherited_by_process_idle_timeout() {
        for (harness, source) in [
            ("codex", "process"),
            ("opencode", "process"),
            ("opencode", "backend_inference"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let id = "legacy-process-prompt-fields";
            let mut meta = test_metadata(id);
            meta.harness = harness.into();
            meta.metadata_source = source.into();
            meta.observed_status = Some("idle".into());
            meta.attention = Some("idle".into());
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Old chat question?".into());
            meta.suggested_options = Some(vec!["Old option".into()]);
            store.write_session(&meta);

            let (outcome, _) = store
                .merge_peon_inference_with_history_policy_scoped(
                    id,
                    &peon_inference_with_summary(Some("Fresh summary"), 0.8),
                    "later",
                    None,
                    Some("Fresh summary"),
                    PeonAttentionPolicy::NonPrompt,
                )
                .unwrap();
            assert_eq!(outcome, PeonMergeOutcome::Applied, "{harness} {source}");
            let stored = store.read_session(id).unwrap();
            assert_eq!(stored.observed_status.as_deref(), Some("idle"));
            assert_eq!(stored.attention.as_deref(), Some("idle"));
            assert_eq!(stored.needs_user_input, None, "{harness} {source}");
            assert_eq!(stored.detected_question, None, "{harness} {source}");
            assert_eq!(stored.suggested_options, None, "{harness} {source}");
            assert_eq!(stored.summary.as_deref(), Some("Fresh summary"));
        }
    }

    #[test]
    fn peon_nonprompt_does_not_clear_hook_owned_prompt_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "hook-owned-prompt-fields";
        let mut meta = test_metadata(id);
        meta.harness = "opencode".into();
        meta.metadata_source = "agent".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Hook-owned question".into());
        meta.suggested_options = Some(vec!["Hook option".into()]);
        store.write_session(&meta);
        store
            .merge_peon_inference_with_history_policy_scoped(
                id,
                &peon_inference_with_summary(Some("New diagnostic"), 0.8),
                "later",
                None,
                Some("New diagnostic"),
                PeonAttentionPolicy::PreserveHook {
                    status: "waiting_for_input",
                    confidence: 1.0,
                    source: "agent",
                },
            )
            .unwrap();
        let stored = store.read_session(id).unwrap();
        assert_eq!(stored.metadata_source, "agent");
        assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(stored.needs_user_input, Some(true));
        assert_eq!(
            stored.detected_question.as_deref(),
            Some("Hook-owned question")
        );
        assert_eq!(stored.suggested_options, Some(vec!["Hook option".into()]));
        assert_eq!(stored.summary.as_deref(), Some("New diagnostic"));
    }

    #[test]
    fn merge_peon_inference_bumps_last_activity_when_only_the_detected_question_changes() {
        // observed_status/summary/next_action can stay identical while a fresh
        // question appears — that's still a change to the situation hero
        // (situationHeadline prefers detectedQuestion first), so it must count
        // as activity even though the other fields didn't move.
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "peon-new-question";
        store.write_session(&test_metadata(id));

        let inf = crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            phase: None,
            summary: Some("Same summary".into()),
            next_action: None,
            needs_user_input: Some(true),
            detected_question: Some("Proceed with A or B?".into()),
            suggested_options: Some(vec!["A".into(), "B".into()]),
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference_with_history(id, &inf, "t1", None, None)
            .unwrap();
        assert_eq!(store.read_session(id).unwrap().last_activity, "t1");

        let inf2 = crate::peon::PeonInference {
            detected_question: Some("Proceed with C or D?".into()),
            suggested_options: Some(vec!["C".into(), "D".into()]),
            ..inf
        };
        store
            .merge_peon_inference_with_history(id, &inf2, "t2", None, None)
            .unwrap();
        let updated = store.read_session(id).unwrap();
        assert_eq!(
            updated.last_activity, "t2",
            "a new detected question is a real situation change even when status/summary repeat"
        );
        assert_eq!(
            updated.detected_question.as_deref(),
            Some("Proceed with C or D?")
        );
    }

    #[cfg(unix)]
    #[test]
    fn repeated_summaries_use_cached_checkpoint_after_internal_unrelated_append() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "cached-checkpoint";
        store.write_session(&test_metadata(id));
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.8), "t1", None)
            .unwrap();
        store.append_event(
            id,
            &Event {
                event_type: "session.status".into(),
                timestamp: "t2".into(),
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );

        let path = store.events_dir().join(format!("{id}.ndjson"));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.9), "t3", None)
            .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        let checkpoints: Vec<_> = store
            .read_events(id)
            .into_iter()
            .filter(|event| event.summary.is_some() && event.source.is_some())
            .collect();
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0].summary.as_deref(), Some("A"));
    }

    #[cfg(unix)]
    #[test]
    fn checkpoint_cache_initializes_from_disk_after_restart() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let id = "restart-checkpoint";
        {
            let store = MetadataStore::new(dir.path());
            store.write_session(&test_metadata(id));
            store
                .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.8), "t1", None)
                .unwrap();
        }

        let store = MetadataStore::new(dir.path());
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.9), "t2", None)
            .unwrap();
        let path = store.events_dir().join(format!("{id}.ndjson"));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 1.0), "t3", None)
            .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        let checkpoints = store
            .read_events(id)
            .into_iter()
            .filter(|event| event.summary.is_some() && event.source.is_some())
            .count();
        assert_eq!(checkpoints, 1);
    }

    #[test]
    fn external_event_append_invalidates_cached_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "external-checkpoint";
        store.write_session(&test_metadata(id));
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.8), "t1", None)
            .unwrap();

        let external = serde_json::to_string(&Event {
            event_type: "external.checkpoint".into(),
            timestamp: "t2".into(),
            status: "running".into(),
            observed_status: None,
            confidence: Some(0.9),
            summary: Some("B".into()),
            source: Some("agent".into()),
            recommendation_id: None,
        })
        .unwrap();
        let path = store.events_dir().join(format!("{id}.ndjson"));
        writeln!(
            fs::OpenOptions::new().append(true).open(path).unwrap(),
            "{external}"
        )
        .unwrap();

        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("B"), 1.0), "t3", None)
            .unwrap();

        let checkpoints: Vec<_> = store
            .read_events(id)
            .into_iter()
            .filter(|event| event.summary.is_some() && event.source.is_some())
            .collect();
        assert_eq!(checkpoints.len(), 2);
        assert_eq!(checkpoints[1].summary.as_deref(), Some("B"));
        assert_eq!(checkpoints[1].source.as_deref(), Some("agent"));
    }

    #[test]
    fn external_checkpoint_between_write_and_stamp_invalidates_cache() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "interleaved-checkpoint";
        store.write_session(&test_metadata(id));

        let external = serde_json::to_string(&Event {
            event_type: "external.checkpoint".into(),
            timestamp: "t2".into(),
            status: "running".into(),
            observed_status: None,
            confidence: Some(0.9),
            summary: Some("B".into()),
            source: Some("agent".into()),
            recommendation_id: None,
        })
        .unwrap();
        let injected = Arc::new(AtomicBool::new(false));
        let injected_for_hook = injected.clone();
        *store.after_event_write.lock().unwrap() = Some(Box::new(move |path| {
            if !injected_for_hook.swap(true, Ordering::SeqCst) {
                writeln!(
                    fs::OpenOptions::new().append(true).open(path).unwrap(),
                    "{external}"
                )
                .unwrap();
            }
        }));

        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.8), "t1", None)
            .unwrap();
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 1.0), "t3", None)
            .unwrap();

        let summaries: Vec<_> = store
            .read_events(id)
            .into_iter()
            .filter_map(|event| event.source.and(event.summary))
            .collect();
        assert_eq!(summaries, ["A", "B", "A"]);
    }

    #[test]
    fn peon_missing_and_whitespace_summaries_do_not_create_checkpoints() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("peon-empty-checkpoints"));

        for (timestamp, summary) in [("t1", None), ("t2", Some(" \t\n "))] {
            store
                .merge_peon_inference(
                    "peon-empty-checkpoints",
                    &peon_inference_with_summary(summary, 0.7),
                    timestamp,
                    None,
                )
                .unwrap();
        }

        let events = store.read_events("peon-empty-checkpoints");
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .all(|event| event.summary.is_none() && event.source.is_none()));
    }

    #[test]
    fn read_events_returns_empty_for_missing_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let events = store.read_events("nonexistent");
        assert!(events.is_empty());
    }

    #[test]
    fn merge_peon_inference_renames_session_when_harness_detected() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: "rename-test".into(),
            label: "Session abc12345".into(),
            label_source: LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp".into(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: "/tmp".into(),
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

        // First inference: harness detected, no model
        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: Some("claude-code".into()),
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("rename-test", &inf, "t1", None)
            .unwrap();
        let meta = store.read_session("rename-test").unwrap();
        // Peon no longer updates the label — harness/model are recorded but label is unchanged
        assert_eq!(meta.label, "Session abc12345");
        assert_eq!(meta.harness, "claude-code");
        assert_eq!(meta.model, "");

        let inf2 = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.9,
            detected_harness: Some("claude-code".into()),
            detected_model: Some("claude-sonnet-4-5".into()),
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("rename-test", &inf2, "t2", None)
            .unwrap();
        let meta2 = store.read_session("rename-test").unwrap();
        assert_eq!(meta2.label, "Session abc12345");
        assert_eq!(meta2.harness, "claude-code");
        assert_eq!(meta2.model, "claude-sonnet-4-5");
    }

    #[test]
    fn merge_peon_inference_does_not_touch_label() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("label-untouched");
        meta.label = "Session label12345".into();
        store.write_session(&meta);

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: Some("Fixing the login redirect bug".into()),
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("label-untouched", &inf, "t1", None)
            .unwrap();

        let updated = store.read_session("label-untouched").unwrap();
        // Peon's turn-by-turn summary must never clobber the session label/topic
        // (ADR 0029) — summary is free to change while label stays put.
        assert_eq!(updated.label, "Session label12345");
        assert_eq!(
            updated.summary.as_deref(),
            Some("Fixing the login redirect bug")
        );
    }

    #[test]
    fn merge_peon_inference_preserves_lifecycle_status_and_writes_observer_status() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: "test-peon-observer".into(),
            label: "Test".into(),
            label_source: LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp".into(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: "/tmp".into(),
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

        let inf = crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            phase: Some("review".into()),
            summary: Some("Needs a decision".into()),
            next_action: Some("Pick an option".into()),
            needs_user_input: Some(true),
            detected_question: Some("Proceed?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.82,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };

        store
            .merge_peon_inference("test-peon-observer", &inf, "later", None)
            .unwrap();

        let meta = store.read_session("test-peon-observer").unwrap();
        assert_eq!(meta.status, "running");

        let path = store.sessions_dir().join("test-peon-observer.json");
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(raw["observedStatus"], "waiting_for_input");
        assert_eq!(raw["summary"], "Needs a decision");
        assert_eq!(raw["needsUserInput"], true);
        assert_eq!(raw["peonLastInference"], "later");
    }

    #[test]
    fn peon_inference_cannot_resume_finished_state_to_working() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        for finished_status in [
            "idle",
            "waiting_for_input",
            "blocked",
            "failed",
            "stale",
            "done",
        ] {
            let id = format!("finished-{finished_status}");
            let mut meta = test_metadata(&id);
            meta.observed_status = Some(finished_status.into());
            meta.attention = canonical_attention(Some(finished_status));
            store.write_session(&meta);

            let inf = crate::peon::PeonInference {
                observed_status: Some("working".into()),
                phase: None,
                summary: Some("still chattering".into()),
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                confidence: 0.9,
                detected_harness: None,
                detected_model: None,
                harness_session_id: None,
                prompt_suggestion: None,
                workflow_observations: Vec::new(),
            };
            store
                .merge_peon_inference(&id, &inf, "later", None)
                .unwrap();

            let updated = store.read_session(&id).unwrap();
            assert_eq!(
                updated.observed_status.as_deref(),
                Some(finished_status),
                "observer-only inference should not resume {finished_status} to working"
            );
            assert_eq!(
                updated.attention.as_deref(),
                canonical_attention(Some(finished_status)).as_deref()
            );
            // The whole inference is discarded, not just the status: a "still
            // chattering" summary must not be paired with a stale finished-state
            // badge, and metadata_source must not flip to "peon" for a field that
            // was never actually updated.
            assert_eq!(updated.summary, None);
            assert_eq!(updated.metadata_source, "process");

            let events = store.read_events(&id);
            assert!(
                events.iter().all(|e| e.event_type != "peon.inference"),
                "discarded inference should not be logged as a peon.inference event for {finished_status}"
            );
        }
    }

    #[test]
    fn peon_inference_does_not_resume_preserved_terminal_attention() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("preserved-terminal-attention");
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        store.write_session(&meta);

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.9,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("preserved-terminal-attention", &inf, "later", None)
            .unwrap();

        let updated = store.read_session("preserved-terminal-attention").unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(updated.attention.as_deref(), Some("needs_you"));
    }

    #[test]
    fn suggested_options_cleared_when_question_changes_without_options() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("sess-q-change"));

        let make_inf = |question: &str, options: Option<Vec<String>>| crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            detected_question: Some(question.into()),
            suggested_options: options,
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };

        // Poll 1: question with options
        store
            .merge_peon_inference(
                "sess-q-change",
                &make_inf("Proceed?", Some(vec!["yes".into(), "no".into()])),
                "t1",
                None,
            )
            .unwrap();
        let meta = store.read_session("sess-q-change").unwrap();
        assert_eq!(
            meta.suggested_options.as_deref(),
            Some(["yes".to_string(), "no".to_string()].as_slice())
        );

        // Poll 2: different question, no options — stale options must not persist
        store
            .merge_peon_inference(
                "sess-q-change",
                &make_inf("What filename?", None),
                "t2",
                None,
            )
            .unwrap();
        let meta = store.read_session("sess-q-change").unwrap();
        assert_eq!(meta.detected_question.as_deref(), Some("What filename?"));
        assert!(
            meta.suggested_options.is_none(),
            "stale options must be cleared when question changes"
        );

        // Poll 3: different question WITH new options — new options must survive
        store
            .merge_peon_inference(
                "sess-q-change",
                &make_inf("New question?", Some(vec!["a".into(), "b".into()])),
                "t3",
                None,
            )
            .unwrap();
        let meta = store.read_session("sess-q-change").unwrap();
        assert_eq!(meta.detected_question.as_deref(), Some("New question?"));
        assert_eq!(
            meta.suggested_options.as_deref(),
            Some(["a".to_string(), "b".to_string()].as_slice()),
            "new options must be kept when question changes with options provided"
        );
    }

    #[test]
    fn empty_string_question_does_not_overwrite_real_question() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("sess-q-empty"));

        let inf_real = crate::peon::PeonInference {
            detected_question: Some("Proceed?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            observed_status: None,
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        let inf_empty = crate::peon::PeonInference {
            detected_question: Some("".into()),
            suggested_options: None,
            ..inf_real.clone()
        };

        store
            .merge_peon_inference("sess-q-empty", &inf_real, "t1", None)
            .unwrap();
        store
            .merge_peon_inference("sess-q-empty", &inf_empty, "t2", None)
            .unwrap();

        let meta = store.read_session("sess-q-empty").unwrap();
        assert_eq!(
            meta.detected_question.as_deref(),
            Some("Proceed?"),
            "empty-string question must not overwrite a real question"
        );
        assert_eq!(
            meta.suggested_options.as_deref(),
            Some(["yes".to_string(), "no".to_string()].as_slice()),
            "options must not be cleared by an empty-string question"
        );
    }

    #[test]
    fn suggested_options_kept_when_same_question_repeated_without_options() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("sess-q-repeat"));

        let make_inf = |question: &str, options: Option<Vec<String>>| crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            detected_question: Some(question.into()),
            suggested_options: options,
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };

        store
            .merge_peon_inference(
                "sess-q-repeat",
                &make_inf("Proceed?", Some(vec!["yes".into(), "no".into()])),
                "t1",
                None,
            )
            .unwrap();
        // Same question, no options re-emitted — should retain existing options
        store
            .merge_peon_inference("sess-q-repeat", &make_inf("Proceed?", None), "t2", None)
            .unwrap();
        let meta = store.read_session("sess-q-repeat").unwrap();
        assert_eq!(
            meta.suggested_options.as_deref(),
            Some(["yes".to_string(), "no".to_string()].as_slice()),
            "options for the same question must be retained when re-poll omits them"
        );
    }

    #[test]
    fn peon_nonprompt_status_clears_and_rejects_latched_question_fields() {
        for status in ["working", "idle", "done", "stale"] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let id = format!("peon-nonprompt-{status}");
            let mut meta = test_metadata(&id);
            meta.metadata_source = "peon".into();
            meta.observed_status = Some(status.into());
            meta.attention = canonical_attention(Some(status));
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Old latched question?".into());
            meta.suggested_options = Some(vec!["Yes".into(), "No".into()]);
            store.write_session(&meta);

            // Even if Peon echoes a scrollback question alongside a non-prompt status,
            // prompt fields must be cleared rather than latched.
            let inf = crate::peon::PeonInference {
                observed_status: Some(status.into()),
                phase: Some("implementing".into()),
                summary: Some("Continuing task".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Scrollback question?".into()),
                suggested_options: Some(vec!["A".into(), "B".into()]),
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                confidence: 0.8,
                detected_harness: None,
                detected_model: None,
                harness_session_id: None,
                prompt_suggestion: None,
                workflow_observations: Vec::new(),
            };
            store
                .merge_peon_inference(&id, &inf, "2026-12-07T10:00:00Z", None)
                .unwrap();

            let updated = store.read_session(&id).unwrap();
            assert_eq!(updated.observed_status.as_deref(), Some(status));
            assert_eq!(updated.needs_user_input, None, "status={status}");
            assert_eq!(updated.detected_question, None, "status={status}");
            assert_eq!(updated.suggested_options, None, "status={status}");
        }
    }

    #[test]
    fn peon_leaving_waiting_for_input_clears_stale_question_and_options() {
        let base_waiting = |id: &str| {
            let mut meta = test_metadata(id);
            meta.metadata_source = "peon".into();
            meta.observed_status = Some("waiting_for_input".into());
            meta.attention = Some("needs_you".into());
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Approve migration?".into());
            meta.suggested_options = Some(vec!["Yes".into(), "No".into()]);
            meta
        };

        // Transitioning waiting_for_input -> done/idle/stale/failed without a new
        // question clears the old prompt fields and options.
        for next_status in ["done", "idle", "stale", "failed"] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let id = format!("leave-wait-{next_status}");
            store.write_session(&base_waiting(&id));

            let inf = crate::peon::PeonInference {
                observed_status: Some(next_status.into()),
                phase: None,
                summary: Some(format!("Session is now {next_status}")),
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: (next_status == "failed").then(|| "cargo test".into()),
                failed_test: None,
                capacity_hints: None,
                confidence: 0.85,
                detected_harness: None,
                detected_model: None,
                harness_session_id: None,
                prompt_suggestion: None,
                workflow_observations: Vec::new(),
            };
            store
                .merge_peon_inference(&id, &inf, "2026-12-07T10:01:00Z", None)
                .unwrap();

            let updated = store.read_session(&id).unwrap();
            assert_eq!(updated.observed_status.as_deref(), Some(next_status));
            assert_ne!(updated.attention.as_deref(), Some("needs_you"));
            assert_eq!(updated.needs_user_input, None, "next_status={next_status}");
            assert_eq!(updated.detected_question, None, "next_status={next_status}");
            assert_eq!(updated.suggested_options, None, "next_status={next_status}");
            assert_eq!(updated.last_activity, "2026-12-07T10:01:00Z");
        }

        // Transitioning waiting_for_input -> blocked with a fresh question drops old
        // options and keeps the new question.
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&base_waiting("leave-wait-blocked"));
        let blocked_inf = crate::peon::PeonInference {
            observed_status: Some("blocked".into()),
            phase: None,
            summary: Some("Missing credentials".into()),
            next_action: None,
            needs_user_input: Some(true),
            detected_question: Some("Which registry?".into()),
            suggested_options: None,
            blocker_description: Some("Registry token missing".into()),
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.85,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference(
                "leave-wait-blocked",
                &blocked_inf,
                "2026-12-07T10:02:00Z",
                None,
            )
            .unwrap();
        let blocked = store.read_session("leave-wait-blocked").unwrap();
        assert_eq!(blocked.observed_status.as_deref(), Some("blocked"));
        assert_eq!(blocked.needs_user_input, Some(true));
        assert_eq!(
            blocked.detected_question.as_deref(),
            Some("Which registry?")
        );
        assert_eq!(blocked.suggested_options, None);
    }

    #[test]
    fn peon_explicit_needs_user_input_false_clears_prompt_and_reentry_allows_new_question() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "explicit-false-clear";
        let mut meta = test_metadata(id);
        meta.metadata_source = "peon".into();
        meta.observed_status = Some("blocked".into());
        meta.attention = Some("blocked".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Proceed?".into());
        meta.suggested_options = Some(vec!["Yes".into(), "No".into()]);
        store.write_session(&meta);

        let clear_inf = crate::peon::PeonInference {
            observed_status: Some("blocked".into()),
            phase: None,
            summary: Some("Waiting on external lock".into()),
            next_action: None,
            needs_user_input: Some(false),
            detected_question: Some("Proceed?".into()),
            suggested_options: Some(vec!["Yes".into()]),
            blocker_description: Some("External lock".into()),
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.85,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference(id, &clear_inf, "2026-12-07T10:03:00Z", None)
            .unwrap();

        let cleared = store.read_session(id).unwrap();
        assert_eq!(cleared.needs_user_input, Some(false));
        assert_eq!(cleared.detected_question, None);
        assert_eq!(cleared.suggested_options, None);

        // Re-entering waiting_for_input with a new question (even if needs_user_input
        // is omitted) must not stay suppressed by the previous Some(false).
        let wait_inf = crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            needs_user_input: None,
            detected_question: Some("Retry now?".into()),
            suggested_options: Some(vec!["Retry".into(), "Cancel".into()]),
            ..clear_inf
        };
        store
            .merge_peon_inference(id, &wait_inf, "2026-12-07T10:04:00Z", None)
            .unwrap();

        let waiting = store.read_session(id).unwrap();
        assert_eq!(
            waiting.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(waiting.attention.as_deref(), Some("needs_you"));
        assert_eq!(waiting.detected_question.as_deref(), Some("Retry now?"));
        assert_eq!(
            waiting.suggested_options.as_deref(),
            Some(["Retry".to_string(), "Cancel".to_string()].as_slice())
        );
    }

    #[test]
    fn session_replacements_advance_durable_revision_even_for_identical_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("revisioned");
        let path = store.sessions_dir().join("revisioned.json");
        let revision = || {
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            json.get("metadataRevision").cloned()
        };
        store.try_write_session(&meta).unwrap();
        assert_eq!(revision(), Some(serde_json::json!("1")));
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        assert_eq!(revision(), Some(serde_json::json!("2")));
        assert!(store.try_write_session_if_owned(&meta, &owner).unwrap());
        assert_eq!(revision(), Some(serde_json::json!("3")));
        assert!(!store.try_write_session_if_owned(&meta, &owner).unwrap());
        assert_eq!(revision(), Some(serde_json::json!("3")));
        // A new store must continue the durable revision rather than restart it.
        MetadataStore::new(dir.path())
            .try_write_session(&meta)
            .unwrap();
        assert_eq!(revision(), Some(serde_json::json!("4")));
    }

    #[test]
    fn malformed_or_exhausted_revision_cannot_be_replaced_or_revoke_ownership() {
        for bad in [
            serde_json::json!("18446744073709551615"),
            serde_json::json!("bad"),
            serde_json::json!(3),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let meta = test_metadata("revision-error");
            let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
            let path = store.sessions_dir().join("revision-error.json");
            let mut json = serde_json::to_value(&meta).unwrap();
            json["metadataRevision"] = bad;
            fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
            let before = fs::read(&path).unwrap();
            assert!(store.try_write_session(&meta).is_err());
            assert_eq!(fs::read(&path).unwrap(), before);
            // Restore a readable non-exhausted record without a sidecar write;
            // the rejected write must not have invalidated the prior token.
            json["metadataRevision"] = serde_json::json!("1");
            fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
            assert!(store.try_write_session_if_owned(&meta, &owner).unwrap());
        }
    }

    #[test]
    fn revisioned_read_preserves_legacy_bytes_and_reports_errors_without_quarantine() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("legacy-revision");
        fs::create_dir_all(store.sessions_dir()).unwrap();
        let path = store.sessions_dir().join("legacy-revision.json");
        let legacy = serde_json::to_vec(&meta).unwrap();
        fs::write(&path, &legacy).unwrap();
        for _ in 0..2 {
            let record = store
                .try_read_revisioned_session(&meta.id)
                .unwrap()
                .unwrap();
            assert_eq!(String::from(record.revision), "0");
            assert_eq!(fs::read(&path).unwrap(), legacy);
        }
        assert!(store
            .try_read_revisioned_session("missing")
            .unwrap()
            .is_none());
        for bad in [b"{invalid".as_slice(), b"{}".as_slice()] {
            fs::write(&path, bad).unwrap();
            assert!(store.try_read_revisioned_session(&meta.id).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
            assert!(!corrupt_session_path(&path).exists());
        }
        let mut wrong = meta.clone();
        wrong.id = "someone-else".into();
        fs::write(&path, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert!(store.try_read_revisioned_session(&meta.id).is_err());
    }

    #[test]
    fn revision_checked_update_conflicts_without_invoking_stale_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("revision-conflict");
        store.try_write_session(&meta).unwrap();
        let snapshot = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        let accepted = store
            .try_update_session(&meta.id, &snapshot.revision, |current| {
                current.task = "New work".into();
                Ok(())
            })
            .unwrap();
        assert_eq!(String::from(accepted.revision), "2");
        let path = store.sessions_dir().join("revision-conflict.json");
        let before = fs::read(&path).unwrap();
        let stale = store.try_update_session(&meta.id, &snapshot.revision, |_| {
            panic!("a stale writer must never run its mutation");
        });
        assert!(matches!(
            stale,
            Err(session_transactions::SessionTransactionError::Conflict)
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(store.read_session(&meta.id).unwrap().task, "New work");
    }

    #[test]
    fn rejected_transaction_does_not_advance_revision_or_revoke_native_owner() {
        for change_identity in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let meta = test_metadata("rejected-transaction");
            let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
            let record = store
                .try_read_revisioned_session(&meta.id)
                .unwrap()
                .unwrap();
            let path = store.sessions_dir().join("rejected-transaction.json");
            let before = fs::read(&path).unwrap();
            let outcome = store.try_update_session(&meta.id, &record.revision, |current| {
                current.task = "Must not persist".into();
                if change_identity {
                    current.id = "wrong-target".into();
                    Ok(())
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "invalid patch",
                    ))
                }
            });
            assert!(outcome.is_err());
            assert_eq!(fs::read(&path).unwrap(), before);
            assert!(!store.sessions_dir().join("wrong-target.json").exists());
            assert!(store.try_write_session_if_owned(&meta, &owner).unwrap());
        }
    }

    #[test]
    fn identical_revision_checked_write_revokes_owned_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("transaction-writer-first");
        meta.attention = Some("needs_you".into());
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        let before = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        let written = store
            .try_update_session(&meta.id, &before.revision, |_| Ok(()))
            .unwrap();
        assert_eq!(String::from(written.revision), "2");
        meta.attention = Some("working".into());
        assert!(!store.try_write_session_if_owned(&meta, &owner).unwrap());
        assert_eq!(
            store.read_session(&meta.id).unwrap().attention.as_deref(),
            Some("needs_you")
        );
    }

    #[test]
    fn owned_clear_holds_final_check_and_replace_against_a_stale_transaction() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MetadataStore::new(dir.path()));
        let mut meta = test_metadata("transaction-clear-first");
        meta.attention = Some("needs_you".into());
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        let before = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        let (at_final_check_tx, at_final_check_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let clear_store = store.clone();
        let clear = std::thread::spawn(move || {
            meta.attention = Some("working".into());
            clear_store.try_write_session_if_owned_when(&meta, &owner, || {
                at_final_check_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                true
            })
        });
        at_final_check_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let writer_store = store.clone();
        let (attempt_tx, attempt_rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            attempt_tx.send(()).unwrap();
            writer_store.try_update_session(
                "transaction-clear-first",
                &before.revision,
                |current| {
                    current.attention = Some("needs_you".into());
                    Ok(())
                },
            )
        });
        attempt_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Inspect the actual shared lane while the clear is at its final check.
        // No time-based sleep or inference from a writer's scheduling is needed.
        let lane = store.session_write_lock("transaction-clear-first");
        assert!(lane.try_lock().is_err());
        release_tx.send(()).unwrap();
        assert!(clear.join().unwrap().unwrap());
        assert!(matches!(
            writer.join().unwrap(),
            Err(session_transactions::SessionTransactionError::Conflict)
        ));
        let after = store
            .try_read_revisioned_session("transaction-clear-first")
            .unwrap()
            .unwrap();
        assert_eq!(after.metadata.attention.as_deref(), Some("working"));
        assert_eq!(String::from(after.revision.clone()), "2");
        // A reread/reapply is ordered after the clear and may commit normally.
        let final_record = store
            .try_update_session("transaction-clear-first", &after.revision, |current| {
                current.task = "After clear".into();
                Ok(())
            })
            .unwrap();
        assert_eq!(final_record.metadata.attention.as_deref(), Some("working"));
        assert_eq!(String::from(final_record.revision), "3");
    }

    #[test]
    fn transaction_staging_failure_preserves_revision_and_owned_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("transaction-io-error");
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        let snapshot = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        let path = store.sessions_dir().join("transaction-io-error.json");
        let before = fs::read(&path).unwrap();
        let fault = atomic_write::testing::install(|point, _| {
            assert_eq!(point, atomic_write::testing::SyncPoint::File);
            Err(std::io::Error::other("staging sync failed"))
        });
        let result = store.try_update_session(&meta.id, &snapshot.revision, |current| {
            current.task = "Must not publish".into();
            Ok(())
        });
        assert!(matches!(
            result,
            Err(session_transactions::SessionTransactionError::Io(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        drop(fault);
        assert!(store.try_write_session_if_owned(&meta, &owner).unwrap());
        assert_eq!(store.read_session(&meta.id).unwrap().task, meta.task);
    }

    #[test]
    fn invalid_revisioned_records_never_invoke_a_transaction_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("invalid-transaction");
        store.try_write_session(&meta).unwrap();
        let revision = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap()
            .revision;
        let path = store.sessions_dir().join("invalid-transaction.json");
        for bytes in [b"{bad".to_vec(), {
            let mut value = serde_json::to_value(&meta).unwrap();
            value["metadataRevision"] = serde_json::json!("18446744073709551615");
            serde_json::to_vec(&value).unwrap()
        }] {
            fs::write(&path, &bytes).unwrap();
            let expected = if bytes.starts_with(b"{bad") {
                revision.clone()
            } else {
                store
                    .try_read_revisioned_session(&meta.id)
                    .unwrap()
                    .unwrap()
                    .revision
            };
            let result = store.try_update_session(&meta.id, &expected, |_| {
                panic!("malformed or exhausted records must fail before mutation");
            });
            assert!(matches!(
                result,
                Err(session_transactions::SessionTransactionError::Io(_))
            ));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        let result = store.try_update_session(&meta.id, &revision, |_| {
            panic!("a missing record must never be created by a transaction");
        });
        assert!(
            matches!(result, Err(session_transactions::SessionTransactionError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound)
        );
        assert!(!path.exists());
    }

    #[test]
    fn split_metadata_provenance_survives_round_trip_independently_of_work_source() {
        let mut value = serde_json::to_value(test_metadata("provenance-roundtrip")).unwrap();
        value["metadataSource"] = serde_json::json!("peon");
        value["attentionSource"] = serde_json::json!("agent");
        value["attentionConfidence"] = serde_json::json!(1.0);
        value["attentionOrigin"] = serde_json::json!("direct_agent");
        value["attentionUpdatedAt"] = serde_json::json!("2026-10-15T11:00:00Z");
        value["workMetadataUpdatedAt"] = serde_json::json!("2026-10-15T10:00:00Z");
        value["summarySource"] = serde_json::json!("agent");
        value["summaryConfidence"] = serde_json::json!(1.0);
        value["summaryObservedAt"] = serde_json::json!("2026-10-15T10:30:00Z");
        let decoded: SessionMetadata = serde_json::from_value(value.clone()).unwrap();
        let encoded = serde_json::to_value(decoded).unwrap();
        for field in [
            "attentionSource",
            "attentionConfidence",
            "attentionOrigin",
            "attentionUpdatedAt",
            "workMetadataUpdatedAt",
            "summarySource",
            "summaryConfidence",
            "summaryObservedAt",
        ] {
            assert_eq!(encoded.get(field), value.get(field), "{field}");
        }
        assert_eq!(encoded["metadataSource"], "peon");
    }

    #[test]
    fn work_only_transaction_preserves_attention_owner_and_revision() {
        use session_transactions::WriteScope;
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("work-only-owner");
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        let record = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        store
            .try_update_session_scoped(&meta.id, &record.revision, WriteScope::WORK, |current| {
                current.task = "New work metadata".into();
                Ok(())
            })
            .unwrap();
        let mut cleared = store.read_session(&meta.id).unwrap();
        cleared.attention = Some("working".into());
        assert!(store.try_write_session_if_owned(&cleared, &owner).unwrap());
        assert_eq!(
            store.read_session(&meta.id).unwrap().task,
            "New work metadata"
        );
    }

    fn test_metadata(id: &str) -> SessionMetadata {
        SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: id.into(),
            label: "Test".into(),
            label_source: LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp".into(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: "/tmp".into(),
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
        }
    }

    #[test]
    fn write_and_read_workspace_memory() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        store.write_workspace_memory(&WorkspaceMemory {
            last_active_session_id: Some("session-1".into()),
            last_active_at: Some("2026-06-17T12:00:00Z".into()),
            active_harness_ids: vec![],
            active_harness_revision: 0,
        });

        let memory = store.read_workspace_memory().unwrap();
        assert_eq!(memory.last_active_session_id.as_deref(), Some("session-1"));
        assert_eq!(
            memory.last_active_at.as_deref(),
            Some("2026-06-17T12:00:00Z")
        );
    }

    #[test]
    fn codex_hook_observation_round_trips_and_can_be_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let observation = CodexHookObservation {
            fingerprint: "a".repeat(64),
            observed_at: "2026-08-27T12:00:00Z".into(),
        };

        store.write_codex_hook_observation(&observation);
        assert_eq!(store.read_codex_hook_observation(), Some(observation));
        store.clear_codex_hook_observation();
        assert_eq!(store.read_codex_hook_observation(), None);
    }

    #[test]
    fn read_all_sessions_includes_resume_memory() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("remembered");
        meta.resume = Some(crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: Some("sess-abc".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-17T12:00:00Z".into()),
        });
        store.write_session(&meta);

        let all = store.read_all_sessions().unwrap();

        assert_eq!(all.len(), 1);
        assert_eq!(
            all[0]
                .resume
                .as_ref()
                .and_then(|r| r.harness_session_id.as_deref()),
            Some("sess-abc"),
        );
    }

    #[test]
    fn harness_session_report_writes_resume_memory_and_capture_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("capture-test"));

        let result = store.merge_harness_session_report(
            "capture-test",
            &HarnessSessionReport {
                harness_session_id: "native-123".into(),
                source: "opencode_env".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
        );

        assert_eq!(result, HarnessSessionMergeResult::Accepted);
        let updated = store.read_session("capture-test").unwrap();
        let resume = updated.resume.unwrap();
        assert_eq!(resume.state, ResumeState::Available);
        assert_eq!(resume.preferred_strategy, ResumeStrategy::Exact);
        assert_eq!(resume.harness_session_id.as_deref(), Some("native-123"));
        assert_eq!(resume.last_seen_at.as_deref(), Some("2026-06-26T12:00:00Z"));
        assert_eq!(
            updated.harness_session_id_source.as_deref(),
            Some("opencode_env")
        );
        assert_eq!(updated.harness_session_id_confidence, Some(0.98));
        assert_eq!(
            updated.harness_session_id_captured_at.as_deref(),
            Some("2026-06-26T12:00:00Z")
        );
    }

    #[test]
    fn harness_session_report_returns_persist_failed_when_session_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("capture-write-fail"));
        std::fs::create_dir_all(
            store
                .sessions_dir()
                .join("capture-write-fail.json.write-blocked"),
        )
        .unwrap();

        let result = store.merge_harness_session_report(
            "capture-write-fail",
            &HarnessSessionReport {
                harness_session_id: "native-failed".into(),
                source: "opencode_env".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
        );

        assert_eq!(result, HarnessSessionMergeResult::PersistFailed);
        assert!(store
            .read_session("capture-write-fail")
            .unwrap()
            .resume
            .is_none());
        assert!(!store
            .read_events("capture-write-fail")
            .iter()
            .any(|event| event.event_type == "session.harness_session_captured"));
    }

    #[test]
    fn lower_confidence_harness_session_report_does_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("confidence-test");
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("native-high".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-26T11:00:00Z".into()),
        });
        meta.harness_session_id_source = Some("opencode_env".into());
        meta.harness_session_id_confidence = Some(0.98);
        meta.harness_session_id_captured_at = Some("2026-06-26T11:00:00Z".into());
        store.write_session(&meta);

        let result = store.merge_harness_session_report(
            "confidence-test",
            &HarnessSessionReport {
                harness_session_id: "native-low".into(),
                source: "peon".into(),
                confidence: 0.50,
            },
            "2026-06-26T12:00:00Z",
        );

        assert_eq!(result, HarnessSessionMergeResult::IgnoredLowerConfidence);
        let updated = store.read_session("confidence-test").unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|r| r.harness_session_id.as_deref()),
            Some("native-high"),
        );
        assert_eq!(
            updated.harness_session_id_source.as_deref(),
            Some("opencode_env")
        );
        assert_eq!(updated.harness_session_id_confidence, Some(0.98));
    }

    #[test]
    fn codex_native_id_cannot_change_without_an_authorized_reset() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("codex-id-stability");
        meta.harness = "codex".into();
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("owning-thread".into()),
            latest_fallback: true,
            last_seen_at: None,
        });
        meta.harness_session_id_source = Some("codex_hook".into());
        meta.harness_session_id_confidence = Some(0.98);
        store.write_session(&meta);

        let result = store.merge_harness_session_report_with_identity_replacement(
            "codex-id-stability",
            &HarnessSessionReport {
                harness_session_id: "nested-thread".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
            false,
        );

        assert_eq!(result, HarnessSessionMergeResult::IgnoredIdentityChange);
        let updated = store.read_session("codex-id-stability").unwrap();
        assert_eq!(
            updated.resume.unwrap().harness_session_id.as_deref(),
            Some("owning-thread")
        );
    }

    #[test]
    fn codex_native_id_cannot_be_replaced_after_a_lower_trust_capture() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("codex-id-lower-trust");
        meta.harness = "codex".into();
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("peon-thread".into()),
            latest_fallback: false,
            last_seen_at: None,
        });
        meta.harness_session_id_source = Some("peon".into());
        meta.harness_session_id_confidence = Some(0.4);
        store.write_session(&meta);

        let result = store.merge_harness_session_report_with_identity_replacement(
            "codex-id-lower-trust",
            &HarnessSessionReport {
                harness_session_id: "nested-codex-thread".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
            false,
        );

        assert_eq!(result, HarnessSessionMergeResult::IgnoredIdentityChange);
        assert_eq!(
            store
                .read_session("codex-id-lower-trust")
                .unwrap()
                .resume
                .unwrap()
                .harness_session_id
                .as_deref(),
            Some("peon-thread")
        );
    }

    #[test]
    fn codex_native_id_changes_after_explicit_session_reset() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("codex-id-reset");
        meta.harness = "codex".into();
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("before-clear".into()),
            latest_fallback: true,
            last_seen_at: None,
        });
        meta.harness_session_id_source = Some("codex_hook".into());
        meta.harness_session_id_confidence = Some(0.98);
        store.write_session(&meta);

        let result = store.merge_harness_session_report_with_identity_replacement(
            "codex-id-reset",
            &HarnessSessionReport {
                harness_session_id: "after-clear".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
            true,
        );

        assert_eq!(result, HarnessSessionMergeResult::Accepted);
        assert_eq!(
            store
                .read_session("codex-id-reset")
                .unwrap()
                .resume
                .unwrap()
                .harness_session_id
                .as_deref(),
            Some("after-clear")
        );
    }

    #[test]
    fn antigravity_hook_identity_cannot_be_replaced_by_differing_equal_confidence_report() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("antigravity-id-stability");
        meta.harness = "antigravity".into();
        store.write_session(&meta);

        let initial = store.merge_harness_session_report(
            "antigravity-id-stability",
            &HarnessSessionReport {
                harness_session_id: "root-conv-1".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:00:00Z",
        );
        assert_eq!(initial, HarnessSessionMergeResult::Accepted);

        let events_after_initial = store.read_events("antigravity-id-stability").len();

        let replacement = store.merge_harness_session_report(
            "antigravity-id-stability",
            &HarnessSessionReport {
                harness_session_id: "child-conv-2".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:01:00Z",
        );
        assert_eq!(
            replacement,
            HarnessSessionMergeResult::IgnoredIdentityChange
        );

        let higher_conf_replacement = store.merge_harness_session_report(
            "antigravity-id-stability",
            &HarnessSessionReport {
                harness_session_id: "other-conv-3".into(),
                source: "antigravity_hook".into(),
                confidence: 1.0,
            },
            "2027-01-01T15:02:00Z",
        );
        assert_eq!(
            higher_conf_replacement,
            HarnessSessionMergeResult::IgnoredIdentityChange
        );

        // A same-ID report from a foreign source must not overwrite harness_session_id_source
        // to unlock a subsequent identity replacement.
        let foreign_same_id = store.merge_harness_session_report(
            "antigravity-id-stability",
            &HarnessSessionReport {
                harness_session_id: "root-conv-1".into(),
                source: "other".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:03:00Z",
        );
        assert_eq!(
            foreign_same_id,
            HarnessSessionMergeResult::IgnoredIdentityChange
        );
        let foreign_hijack = store.merge_harness_session_report(
            "antigravity-id-stability",
            &HarnessSessionReport {
                harness_session_id: "hijacked-conv-4".into(),
                source: "other".into(),
                confidence: 0.99,
            },
            "2027-01-01T15:04:00Z",
        );
        assert_eq!(
            foreign_hijack,
            HarnessSessionMergeResult::IgnoredIdentityChange
        );

        let updated = store.read_session("antigravity-id-stability").unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("root-conv-1")
        );
        assert_eq!(
            updated.harness_session_id_source.as_deref(),
            Some("antigravity_hook")
        );
        assert_eq!(updated.harness_session_id_confidence, Some(0.98));
        assert_eq!(
            updated.harness_session_id_captured_at.as_deref(),
            Some("2027-01-01T15:00:00Z")
        );
        assert_eq!(
            store.read_events("antigravity-id-stability").len(),
            events_after_initial,
            "ignored Antigravity identity replacement must not append a capture event"
        );
    }

    #[test]
    fn antigravity_hook_can_upgrade_lower_confidence_peon_capture_once_then_locks() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("antigravity-peon-upgrade");
        meta.harness = "antigravity".into();
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("peon-guess".into()),
            latest_fallback: true,
            last_seen_at: Some("2027-01-01T15:00:00Z".into()),
        });
        meta.harness_session_id_source = Some("peon".into());
        meta.harness_session_id_confidence = Some(0.50);
        store.write_session(&meta);

        let upgraded = store.merge_harness_session_report(
            "antigravity-peon-upgrade",
            &HarnessSessionReport {
                harness_session_id: "root-conv-1".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:01:00Z",
        );
        assert_eq!(upgraded, HarnessSessionMergeResult::Accepted);

        let repeated = store.merge_harness_session_report(
            "antigravity-peon-upgrade",
            &HarnessSessionReport {
                harness_session_id: "root-conv-1".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:02:00Z",
        );
        assert_eq!(repeated, HarnessSessionMergeResult::IgnoredUnchanged);

        let blocked = store.merge_harness_session_report(
            "antigravity-peon-upgrade",
            &HarnessSessionReport {
                harness_session_id: "child-conv-2".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2027-01-01T15:03:00Z",
        );
        assert_eq!(blocked, HarnessSessionMergeResult::IgnoredIdentityChange);

        let updated = store.read_session("antigravity-peon-upgrade").unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("root-conv-1")
        );
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|resume| resume.last_seen_at.as_deref()),
            Some("2027-01-01T15:02:00Z")
        );
    }

    #[test]
    fn equal_confidence_harness_session_report_can_refresh_same_value() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("equal-confidence-test");
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("native-123".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-26T11:00:00Z".into()),
        });
        meta.harness_session_id_source = Some("opencode_env".into());
        meta.harness_session_id_confidence = Some(0.98);
        meta.harness_session_id_captured_at = Some("2026-06-26T11:00:00Z".into());
        store.write_session(&meta);

        let result = store.merge_harness_session_report(
            "equal-confidence-test",
            &HarnessSessionReport {
                harness_session_id: "native-123".into(),
                source: "claude_hook".into(),
                confidence: 0.98,
            },
            "2026-06-26T12:00:00Z",
        );

        assert_eq!(result, HarnessSessionMergeResult::Accepted);
        let updated = store.read_session("equal-confidence-test").unwrap();
        assert_eq!(
            updated.harness_session_id_source.as_deref(),
            Some("claude_hook")
        );
        assert_eq!(
            updated.harness_session_id_captured_at.as_deref(),
            Some("2026-06-26T12:00:00Z")
        );
    }

    #[test]
    fn repeated_codex_session_report_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("codex-same-id");
        meta.harness = "codex".into();
        store.write_session(&meta);

        let report = HarnessSessionReport {
            harness_session_id: "thread-123".into(),
            source: "codex_hook".into(),
            confidence: 0.98,
        };
        let first_result =
            store.merge_harness_session_report("codex-same-id", &report, "2026-06-26T11:00:00Z");
        assert_eq!(first_result, HarnessSessionMergeResult::Accepted);
        let result =
            store.merge_harness_session_report("codex-same-id", &report, "2026-06-26T12:00:00Z");

        assert_eq!(result, HarnessSessionMergeResult::IgnoredUnchanged);
        let updated = store.read_session("codex-same-id").unwrap();
        assert_eq!(
            updated.harness_session_id_captured_at.as_deref(),
            Some("2026-06-26T11:00:00Z")
        );
        assert_eq!(
            updated.resume.unwrap().last_seen_at.as_deref(),
            Some("2026-06-26T12:00:00Z")
        );
        assert_eq!(
            store
                .read_events("codex-same-id")
                .iter()
                .filter(|event| event.event_type == "session.harness_session_captured")
                .count(),
            1
        );
    }

    #[test]
    fn agent_attention_signal_overwrites_lower_priority_source() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-accept-test");
        meta.metadata_source = "process".into();
        store.write_session(&meta);

        let result = store.merge_agent_attention_signal_with_plan(
            "attention-accept-test",
            "waiting_for_input",
            None,
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "agent",
            1.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::Accepted);
        let updated = store.read_session("attention-accept-test").unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(updated.metadata_source, "process");
        assert_eq!(
            updated.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(updated.provenance.attention_confidence, Some(1.0));
    }

    #[test]
    fn agent_attention_signal_sets_summary_from_message() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("attention-message-test");
        store.write_session(&meta);

        store.merge_agent_attention_signal_with_plan(
            "attention-message-test",
            "waiting_for_input",
            Some("Needs approval to proceed"),
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "agent",
            1.0,
            false,
        );

        let updated = store.read_session("attention-message-test").unwrap();
        assert_eq!(
            updated.summary.as_deref(),
            Some("Needs approval to proceed")
        );
    }

    #[test]
    fn attention_summary_checkpoints_dedupe_across_event_types_and_sources() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("attention-checkpoints"));

        store
            .merge_peon_inference(
                "attention-checkpoints",
                &peon_inference_with_summary(Some("A"), 0.7),
                "t0",
                None,
            )
            .unwrap();
        store.append_event(
            "attention-checkpoints",
            &Event {
                event_type: "session.status".into(),
                timestamp: "t0.5".into(),
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );

        for (timestamp, message, source, confidence) in [
            ("t1", Some("A"), "debug", 0.0),
            ("t2", Some("B"), "debug", 0.1),
            ("t2.5", Some("B"), "agent", 1.0),
            ("t3", None, "agent", 1.0),
            ("t4", Some("   "), "agent", 1.0),
            ("t5", Some("A"), "agent", 0.8),
        ] {
            assert_eq!(
                store.merge_agent_attention_signal_with_plan(
                    "attention-checkpoints",
                    "waiting_for_input",
                    message,
                    &PlanPathUpdate::Unchanged,
                    timestamp,
                    source,
                    confidence,
                    false,
                ),
                AttentionMergeResult::Accepted
            );
        }

        let checkpoints: Vec<_> = store
            .read_events("attention-checkpoints")
            .into_iter()
            .filter(|event| event.summary.is_some())
            .collect();
        assert_eq!(checkpoints.len(), 3);
        assert_eq!(checkpoints[0].summary.as_deref(), Some("A"));
        assert_eq!(checkpoints[0].source.as_deref(), Some("peon"));
        assert_eq!(checkpoints[0].confidence, Some(0.7));
        assert_eq!(checkpoints[1].summary.as_deref(), Some("B"));
        assert_eq!(checkpoints[1].source.as_deref(), Some("debug"));
        assert_eq!(checkpoints[1].confidence, Some(0.1));
        assert_eq!(checkpoints[2].summary.as_deref(), Some("A"));
        assert_eq!(checkpoints[2].source.as_deref(), Some("agent"));
        assert_eq!(checkpoints[2].confidence, Some(0.8));
    }

    #[test]
    fn summary_without_source_does_not_suppress_next_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "summary-only-event";
        store.write_session(&test_metadata(id));
        store
            .merge_peon_inference(id, &peon_inference_with_summary(Some("A"), 0.7), "t1", None)
            .unwrap();
        store.append_event(
            id,
            &Event {
                event_type: "legacy.summary".into(),
                timestamp: "t2".into(),
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: Some("unrelated".into()),
                source: None,
                recommendation_id: None,
            },
        );

        assert_eq!(
            store.merge_agent_attention_signal_with_plan(
                id,
                "waiting_for_input",
                Some("unrelated"),
                &PlanPathUpdate::Unchanged,
                "t3",
                "agent",
                1.0,
                false,
            ),
            AttentionMergeResult::Accepted
        );

        let checkpoints: Vec<_> = store
            .read_events(id)
            .into_iter()
            .filter(|event| event.summary.is_some() && event.source.is_some())
            .collect();
        assert_eq!(checkpoints.len(), 2);
        assert_eq!(checkpoints[1].summary.as_deref(), Some("unrelated"));
        assert_eq!(checkpoints[1].source.as_deref(), Some("agent"));
        assert_eq!(checkpoints[1].confidence, Some(1.0));
    }

    #[test]
    fn agent_attention_signal_updates_plan_path_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("attention-plan-path"));

        assert_eq!(
            store.merge_agent_attention_signal_with_plan(
                "attention-plan-path",
                "waiting_for_input",
                None,
                &PlanPathUpdate::Set("docs/plan.md".into()),
                "2026-07-21T12:00:00Z",
                "agent",
                1.0,
                false,
            ),
            AttentionMergeResult::Accepted,
        );

        let updated = store.read_session("attention-plan-path").unwrap();
        assert_eq!(updated.plan_path.as_deref(), Some("docs/plan.md"));
        assert_eq!(updated.attention.as_deref(), Some("needs_you"));
        assert_eq!(updated.plan_path.unwrap().source, PlanSource::HookReported);
    }

    #[test]
    fn agent_attention_signal_preserves_a_user_selected_plan() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("selected-plan-path");
        meta.plan_path = Some(PlanReference {
            worktree_root: Some("/repo".into()),
            relative_path: "specs/selected.md".into(),
            source: PlanSource::UserSelected,
        });
        store.write_session(&meta);

        assert_eq!(
            store.merge_agent_attention_signal_with_plan(
                "selected-plan-path",
                "working",
                None,
                &PlanPathUpdate::Set("specs/reported.md".into()),
                "2026-08-11T12:00:00Z",
                "agent",
                1.0,
                false,
            ),
            AttentionMergeResult::Accepted,
        );
        let updated = store.read_session("selected-plan-path").unwrap();
        assert_eq!(
            updated.plan_path.unwrap().relative_path,
            "specs/selected.md"
        );
    }

    #[test]
    fn plan_reference_reads_legacy_string_and_writes_anchored_shape() {
        let legacy: PlanReference = serde_json::from_str(r#""specs/plan.md""#).unwrap();
        assert_eq!(legacy.relative_path, "specs/plan.md");
        assert_eq!(legacy.source, PlanSource::Legacy);
        let encoded = serde_json::to_value(PlanReference {
            worktree_root: Some("/repo".into()),
            relative_path: "specs/plan.md".into(),
            source: PlanSource::UserSelected,
        })
        .unwrap();
        assert_eq!(encoded["worktreeRoot"], "/repo");
        assert_eq!(encoded["source"], "user_selected");
    }

    #[test]
    fn agent_attention_signal_cannot_clobber_user_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-user-test");
        meta.metadata_source = "user".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        let result = store.merge_agent_attention_signal_with_plan(
            "attention-user-test",
            "waiting_for_input",
            Some("ignored summary"),
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "agent",
            1.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::Ignored);
        let updated = store.read_session("attention-user-test").unwrap();
        assert_eq!(updated.observed_status.as_deref(), Some("working"));
        assert_eq!(updated.metadata_source, "user");
        assert!(store.read_events("attention-user-test").is_empty());
    }

    #[test]
    fn prompt_authority_wait_and_clear_preserve_user_owned_tuple() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("prompt-user-tuple");
        meta.metadata_source = "user".into();
        meta.observed_status = Some("working".into());
        meta.attention = Some("working".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Keep this question".into());
        meta.suggested_options = Some(vec!["yes".into(), "no".into()]);
        let expected = meta.clone();
        store.write_session(&meta);

        assert_eq!(
            store.merge_prompt_authority_wait("prompt-user-tuple"),
            AttentionMergeResult::Accepted
        );
        assert_eq!(
            store.clear_prompt_authority_tuple("prompt-user-tuple"),
            AttentionMergeResult::Accepted
        );
        let actual = store.read_session("prompt-user-tuple").unwrap();
        assert_eq!(actual.observed_status, expected.observed_status);
        assert_eq!(actual.attention, expected.attention);
        assert_eq!(actual.needs_user_input, expected.needs_user_input);
        assert_eq!(actual.detected_question, expected.detected_question);
        assert_eq!(actual.suggested_options, expected.suggested_options);
    }

    #[test]
    fn debug_source_cannot_clobber_agent_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-debug-vs-agent-test");
        meta.metadata_source = "agent".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        let result = store.merge_agent_attention_signal_with_plan(
            "attention-debug-vs-agent-test",
            "blocked",
            Some("ignored summary"),
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "debug",
            0.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::Ignored);
        let updated = store.read_session("attention-debug-vs-agent-test").unwrap();
        assert_eq!(updated.observed_status.as_deref(), Some("working"));
        assert_eq!(updated.metadata_source, "agent");
        assert!(store
            .read_events("attention-debug-vs-agent-test")
            .is_empty());
    }

    #[test]
    fn debug_source_can_overwrite_lower_priority_sources() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-debug-vs-peon-test");
        meta.metadata_source = "peon".into();
        store.write_session(&meta);

        let result = store.merge_agent_attention_signal_with_plan(
            "attention-debug-vs-peon-test",
            "blocked",
            None,
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "debug",
            0.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::Accepted);
        let updated = store.read_session("attention-debug-vs-peon-test").unwrap();
        assert_eq!(updated.metadata_source, "peon");
        assert_eq!(
            updated.provenance.attention_source.as_deref(),
            Some("debug")
        );
    }

    #[test]
    fn agent_attention_signal_immediately_overwrites_fresh_agent_signal() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-agent-refresh-test");
        meta.metadata_source = "agent".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        // A second hook report landing seconds later (well inside the old
        // 5-minute staleness window) must still apply: it is a fresh turn
        // boundary from the same authoritative hook, not a stale duplicate.
        let result = store.merge_agent_attention_signal_with_plan(
            "attention-agent-refresh-test",
            "waiting_for_input",
            None,
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "agent",
            1.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::Accepted);
        let updated = store.read_session("attention-agent-refresh-test").unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("waiting_for_input")
        );
    }

    #[test]
    fn attention_signal_leaves_work_provenance_and_clock_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("attention-scope-only");
        meta.metadata_source = "peon".into();
        meta.metadata_confidence = 0.4;
        meta.provenance.work_metadata_updated_at = Some("2020-01-01T00:00:00Z".into());
        store.write_session(&meta);
        assert_eq!(
            store.merge_agent_attention_signal_with_plan(
                "attention-scope-only",
                "working",
                None,
                &PlanPathUpdate::Unchanged,
                "2026-10-15T00:00:00Z",
                "agent",
                1.0,
                false,
            ),
            AttentionMergeResult::Accepted
        );
        let current = store.read_session("attention-scope-only").unwrap();
        assert_eq!(current.metadata_source, "peon");
        assert_eq!(current.metadata_confidence, 0.4);
        assert_eq!(
            current.provenance.work_metadata_updated_at.as_deref(),
            Some("2020-01-01T00:00:00Z")
        );
        assert_eq!(
            current.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert!(current.provenance.attention_updated_at.is_some());
    }

    #[test]
    fn owned_native_clear_preserves_intervening_work_update() {
        use session_transactions::WriteScope;
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("native-preserves-work");
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_origin = Some("native_codex".into());
        let token = store.try_write_session_owned(&meta).unwrap().unwrap();
        let mut stale_clear = meta.clone();
        stale_clear.observed_status = Some("working".into());
        stale_clear.attention = Some("working".into());
        store
            .mutate_session("native-preserves-work", WriteScope::WORK, |record| {
                record.task = "new work".into();
                Ok(())
            })
            .unwrap();
        assert!(store
            .try_write_session_if_owned(&stale_clear, &token)
            .unwrap());
        let actual = store.read_session("native-preserves-work").unwrap();
        assert_eq!(actual.task, "new work");
        assert_eq!(actual.observed_status.as_deref(), Some("working"));
    }

    #[test]
    fn agent_attention_signal_returns_not_found_for_unknown_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        let result = store.merge_agent_attention_signal_with_plan(
            "missing-session",
            "waiting_for_input",
            None,
            &PlanPathUpdate::Unchanged,
            "2026-06-26T12:00:00Z",
            "agent",
            1.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::NotFound);
    }

    #[test]
    fn source_priority_ladder_pins_can_overwrite_per_source_pair() {
        use super::source_priority::can_overwrite;

        // Spec ladder: user > agent > peon > backend_inference > process >
        // unknown > debug. Lower-priority sources never overwrite higher ones.
        assert!(!can_overwrite("agent", "user", None));
        assert!(!can_overwrite("peon", "user", None));
        assert!(!can_overwrite("process", "user", None));
        assert!(!can_overwrite("process", "peon", None));
        assert!(!can_overwrite("unknown", "process", None));

        // Equal-priority writes are turn boundaries and always apply.
        assert!(can_overwrite("user", "user", Some(0)));
        assert!(can_overwrite("agent", "agent", Some(0)));
        assert!(can_overwrite("codex_hook", "agent", Some(0)));
        assert!(can_overwrite("agent", "codex_hook", Some(0)));
        assert!(can_overwrite("peon", "peon", Some(0)));

        // Higher-priority sources overwrite lower ones regardless of age.
        assert!(can_overwrite("user", "agent", Some(0)));
        assert!(can_overwrite("agent", "peon", Some(0)));
        assert!(can_overwrite("peon", "process", None));
        assert!(can_overwrite("peon", "backend_inference", None));
        assert!(can_overwrite("peon", "unknown", None));
        assert!(can_overwrite("peon", "", None));
    }

    #[test]
    fn source_priority_peon_may_overwrite_agent_or_codex_hook_only_after_staleness_window() {
        use super::source_priority::can_overwrite;

        // Deliberate window (see the source_priority module docs): a fresh
        // agent or Codex hook signal is protected; a stale one yields to fresh Peon
        // observation of genuinely new terminal output.
        assert!(!can_overwrite("peon", "agent", Some(15)));
        assert!(!can_overwrite("peon", "agent", None));
        assert!(can_overwrite("peon", "agent", Some(16)));
        assert!(!can_overwrite("peon", "codex_hook", Some(15)));
        assert!(!can_overwrite("peon", "codex_hook", None));
        assert!(can_overwrite("peon", "codex_hook", Some(16)));
    }

    #[test]
    fn source_priority_debug_keeps_testing_exception() {
        use super::source_priority::can_overwrite;

        // Debug injection drives live sessions (whose state is process/peon),
        // so it overwrites everything except the two live-signal tiers — a
        // documented exception to its ladder-bottom rank (issue #400).
        assert!(!can_overwrite("debug", "user", None));
        assert!(!can_overwrite("debug", "agent", None));
        assert!(!can_overwrite("debug", "codex_hook", None));
        assert!(can_overwrite("debug", "peon", None));
        assert!(can_overwrite("debug", "process", None));
        assert!(can_overwrite("debug", "debug", Some(0)));
    }

    fn peon_inference(status: &str) -> crate::peon::PeonInference {
        crate::peon::PeonInference {
            observed_status: Some(status.into()),
            phase: None,
            summary: Some("Peon summary".into()),
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.8,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        }
    }

    #[test]
    fn peon_updates_work_during_fresh_agent_attention_without_stealing_wait() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("peon-independent-scopes");
        meta.metadata_source = "peon".into();
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_origin = Some("harness_hook".into());
        meta.provenance.attention_updated_at = Some(crate::workspace_runtime::iso_now());
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        store.write_session(&meta);
        let mut inf = peon_inference("working");
        inf.next_action = Some("inspect logs".into());
        let result = store
            .merge_peon_inference_with_history_policy_scoped(
                "peon-independent-scopes",
                &inf,
                "now",
                None,
                None,
                PeonAttentionPolicy::Infer,
            )
            .unwrap();
        assert_eq!(result, (PeonMergeOutcome::Applied, false));
        let actual = store.read_session("peon-independent-scopes").unwrap();
        assert_eq!(actual.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(actual.attention.as_deref(), Some("needs_you"));
        assert_eq!(actual.next_action.as_deref(), Some("inspect logs"));
        assert_eq!(actual.provenance.attention_source.as_deref(), Some("agent"));
        assert_eq!(actual.metadata_source, "peon");
    }

    #[test]
    fn stale_hook_policy_cannot_protect_a_different_persisted_tuple() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("stale-hook-policy");
        meta.observed_status = Some("blocked".into());
        meta.attention = Some("blocked".into());
        meta.provenance.attention_source = Some("peon".into());
        meta.provenance.attention_confidence = Some(0.5);
        meta.provenance.attention_origin = Some("peon".into());
        store.write_session(&meta);
        let outcome = store
            .merge_peon_inference_with_history_policy_scoped(
                "stale-hook-policy",
                &peon_inference("idle"),
                "later",
                None,
                None,
                PeonAttentionPolicy::PreserveHook {
                    status: "waiting_for_input",
                    confidence: 1.0,
                    source: "agent",
                },
            )
            .unwrap();
        assert_eq!(outcome, (PeonMergeOutcome::Applied, true));
        assert_eq!(
            store
                .read_session("stale-hook-policy")
                .unwrap()
                .observed_status
                .as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn matching_hook_policy_protects_only_hook_owned_attention() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "matching-hook-policy";
        let mut meta = test_metadata(id);
        meta.metadata_source = "peon".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("harness_hook".into());
        meta.provenance.attention_updated_at =
            Some((chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339());
        store.write_session(&meta);
        let policy = PeonAttentionPolicy::PreserveHook {
            status: "waiting_for_input",
            confidence: 1.0,
            source: "agent",
        };

        assert_eq!(
            store
                .merge_peon_inference_with_history_policy_scoped(
                    id,
                    &peon_inference("idle"),
                    "later",
                    None,
                    None,
                    policy,
                )
                .unwrap(),
            (PeonMergeOutcome::Applied, false)
        );
        assert_eq!(
            store.read_session(id).unwrap().observed_status.as_deref(),
            Some("waiting_for_input")
        );

        let mut meta = store.read_session(id).unwrap();
        meta.provenance.attention_origin = Some("agent_reported".into());
        store.write_session(&meta);
        assert_eq!(
            store
                .merge_peon_inference_with_history_policy_scoped(
                    id,
                    &peon_inference("idle"),
                    "later",
                    None,
                    None,
                    policy,
                )
                .unwrap(),
            (PeonMergeOutcome::Applied, true)
        );
        assert_eq!(
            store.read_session(id).unwrap().observed_status.as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn active_legacy_claude_and_copilot_prompt_policy_preserves_attention() {
        for source in ["claude_hook", "copilot_hook"] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let id = format!("legacy-active-{source}");
            let mut meta = test_metadata(&id);
            meta.metadata_source = source.into();
            meta.metadata_confidence = 0.98;
            meta.observed_status = Some("waiting_for_input".into());
            meta.attention = Some("needs_you".into());
            store.write_session(&meta);

            let (outcome, attention_written) = store
                .merge_peon_inference_with_history_policy_scoped(
                    &id,
                    &peon_inference("blocked"),
                    "later",
                    None,
                    Some("Peon summary"),
                    PeonAttentionPolicy::PreserveHook {
                        status: "waiting_for_input",
                        confidence: 0.98,
                        source,
                    },
                )
                .unwrap();
            assert_eq!(outcome, PeonMergeOutcome::Applied);
            assert!(
                !attention_written,
                "active {source} wait must retain attention"
            );
            let stored = store.read_session(&id).unwrap();
            assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
            assert_eq!(stored.summary.as_deref(), Some("Peon summary"));
        }
    }

    #[test]
    fn merge_peon_inference_defends_itself_against_user_source() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("peon-gate-user-test");
        meta.metadata_source = "user".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        // No caller-side gate: the merge itself must refuse and report the
        // user hold so the Peon scheduler can park the session.
        let outcome = store.merge_peon_inference_with_history(
            "peon-gate-user-test",
            &peon_inference("blocked"),
            "2026-06-26T12:00:00Z",
            None,
            Some("Peon summary"),
        );

        assert_eq!(
            outcome.unwrap(),
            PeonMergeOutcome::SkippedHigherPriority {
                permanent_hold: true
            }
        );
        let updated = store.read_session("peon-gate-user-test").unwrap();
        assert_eq!(updated.metadata_source, "user");
        assert_eq!(updated.observed_status.as_deref(), Some("working"));
        assert_eq!(updated.summary.as_deref(), None);
    }

    #[test]
    fn merge_peon_inference_defends_itself_against_fresh_agent_source() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("peon-gate-agent-test");
        meta.metadata_source = "agent".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        // Fresh agent attention and work remain protected. Summary has its
        // own provenance and may still accept a Peon observation.
        let outcome = store.merge_peon_inference_with_history(
            "peon-gate-agent-test",
            &peon_inference("blocked"),
            "2026-06-26T12:00:00Z",
            None,
            Some("Peon summary"),
        );

        assert_eq!(outcome.unwrap(), PeonMergeOutcome::Applied);
        let updated = store.read_session("peon-gate-agent-test").unwrap();
        assert_eq!(updated.metadata_source, "agent");
        assert_eq!(updated.observed_status.as_deref(), Some("working"));
        assert_eq!(updated.summary.as_deref(), Some("Peon summary"));
    }

    #[test]
    fn merge_peon_inference_overwrites_agent_after_staleness_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("peon-gate-stale-agent-test");
        meta.metadata_source = "agent".into();
        meta.observed_status = Some("working".into());
        store.write_session(&meta);

        let path = store.sessions_dir().join("peon-gate-stale-agent-test.json");
        let file = fs::File::options().write(true).open(&path).unwrap();
        let stale = SystemTime::now() - std::time::Duration::from_secs(60);
        file.set_times(
            std::fs::FileTimes::new()
                .set_accessed(stale)
                .set_modified(stale),
        )
        .unwrap();
        drop(file);

        let outcome = store.merge_peon_inference_with_history(
            "peon-gate-stale-agent-test",
            &peon_inference("blocked"),
            "2026-06-26T12:00:00Z",
            None,
            Some("Peon summary"),
        );

        assert_eq!(outcome.unwrap(), PeonMergeOutcome::Applied);
        let updated = store.read_session("peon-gate-stale-agent-test").unwrap();
        assert_eq!(updated.metadata_source, "peon");
        assert_eq!(updated.observed_status.as_deref(), Some("blocked"));
    }

    #[test]
    fn peon_inference_writes_harness_session_id_to_resume_memory() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("session-id-test");
        store.write_session(&meta);

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.9,
            detected_harness: Some("claude-code".into()),
            detected_model: Some("claude-sonnet-4-5".into()),
            harness_session_id: Some("sess-abc123".into()),
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("session-id-test", &inf, "2026-06-20T12:00:00Z", None)
            .unwrap();

        let updated = store.read_session("session-id-test").unwrap();
        let resume = updated.resume.unwrap();
        assert_eq!(resume.state, ResumeState::Available);
        assert_eq!(resume.preferred_strategy, ResumeStrategy::Exact);
        assert_eq!(resume.harness_session_id.as_deref(), Some("sess-abc123"));
        assert_eq!(resume.last_seen_at.as_deref(), Some("2026-06-20T12:00:00Z"));
        assert!(resume.latest_fallback);
    }

    #[test]
    fn peon_inference_does_not_overwrite_higher_confidence_harness_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = test_metadata("peon-confidence-test");
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some("native-high".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-26T11:00:00Z".into()),
        });
        meta.harness_session_id_source = Some("opencode_env".into());
        meta.harness_session_id_confidence = Some(0.98);
        meta.harness_session_id_captured_at = Some("2026-06-26T11:00:00Z".into());
        store.write_session(&meta);

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.7,
            detected_harness: None,
            detected_model: None,
            harness_session_id: Some("native-peon".into()),
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("peon-confidence-test", &inf, "2026-06-26T12:00:00Z", None)
            .unwrap();

        let updated = store.read_session("peon-confidence-test").unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|r| r.harness_session_id.as_deref()),
            Some("native-high"),
        );
        assert_eq!(
            updated.harness_session_id_source.as_deref(),
            Some("opencode_env")
        );
    }

    #[test]
    fn peon_inference_ignores_empty_harness_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("empty-sid-test");
        store.write_session(&meta);

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.9,
            detected_harness: None,
            detected_model: None,
            harness_session_id: Some("".into()),
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        store
            .merge_peon_inference("empty-sid-test", &inf, "2026-06-20T12:00:00Z", None)
            .unwrap();

        let updated = store.read_session("empty-sid-test").unwrap();
        assert!(updated.resume.is_none());
    }

    #[test]
    fn peon_inference_rejects_invalid_harness_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        // Too short
        {
            let meta = test_metadata("short-sid");
            store.write_session(&meta);
            let inf = crate::peon::PeonInference {
                observed_status: Some("working".into()),
                phase: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                confidence: 0.9,
                detected_harness: None,
                detected_model: None,
                harness_session_id: Some("ab".into()),
                prompt_suggestion: None,
                workflow_observations: Vec::new(),
            };
            store
                .merge_peon_inference("short-sid", &inf, "2026-06-20T12:00:00Z", None)
                .unwrap();
            assert!(store.read_session("short-sid").unwrap().resume.is_none());
        }

        // Contains whitespace
        {
            let meta = test_metadata("whitespace-sid");
            store.write_session(&meta);
            let inf = crate::peon::PeonInference {
                observed_status: Some("working".into()),
                phase: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                confidence: 0.9,
                detected_harness: None,
                detected_model: None,
                harness_session_id: Some("not an id".into()),
                prompt_suggestion: None,
                workflow_observations: Vec::new(),
            };
            store
                .merge_peon_inference("whitespace-sid", &inf, "2026-06-20T12:00:00Z", None)
                .unwrap();
            assert!(store
                .read_session("whitespace-sid")
                .unwrap()
                .resume
                .is_none());
        }
    }

    /// Run explicitly with --ignored --nocapture in an optimized test build.
    #[test]
    #[ignore = "manual terminal-history append benchmark"]
    fn terminal_output_append_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let application = crate::session_application::SessionApplication::new(state.clone());
        let path = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .terminal_output_path("append-bench");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for width in [128, 1024] {
            let seed = format!(
                "{TERMINAL_OUTPUT_FILE_MARKER}\n{}",
                format!(
                    "{}\n",
                    encode_terminal_output_record(&TerminalOutputRecord::raw(
                        "x".repeat(width),
                        "\n"
                    ))
                )
                .repeat(750)
            );
            for batch_size in [1, 32] {
                let records = vec![TerminalOutputRecord::raw("new output", "\n"); batch_size];
                let mut samples = Vec::new();
                for _ in 0..7 {
                    fs::write(&path, &seed).unwrap();
                    let start = Instant::now();
                    for _ in 0..100 {
                        application
                            .append_terminal_output_batch("append-bench", black_box(&records));
                    }
                    samples.push(start.elapsed().as_secs_f64() * 1e6 / 100.0);
                }
                samples.sort_by(f64::total_cmp);
                println!(
                    "history_record_bytes={width} batch_records={batch_size} median_us={:.2}",
                    samples[3]
                );
                if let Ok(budget) = std::env::var("ORKWORKS_APPEND_BENCH_MAX_US") {
                    let budget: f64 = budget.parse().expect("benchmark budget in microseconds");
                    assert!(
                        samples[3] < budget,
                        "append median {:.2} us exceeds {budget} us",
                        samples[3]
                    );
                }
            }
        }
    }

    #[test]
    fn terminal_output_round_trip_and_trim() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        let lines: Vec<_> = (0..100)
            .map(|i| TerminalOutputRecord::raw(format!("line {}", i), ""))
            .collect();
        store.append_terminal_output_records("test-session", &lines);

        let read = store.read_terminal_output("test-session", 50);
        assert_eq!(read.len(), 50);
        assert_eq!(read[0], "line 50");
        assert_eq!(read[49], "line 99");

        // Write more lines, trigger inline trim
        let more: Vec<_> = (100..200)
            .map(|i| TerminalOutputRecord::raw(format!("line {}", i), ""))
            .collect();
        store.append_terminal_output_records("test-session", &more);

        // trim to 50
        store.trim_terminal_output("test-session", 50);
        let after_trim = store.read_terminal_output("test-session", 100);
        assert_eq!(after_trim.len(), 50);
        assert_eq!(after_trim[0], "line 150");
        assert_eq!(after_trim[49], "line 199");
    }

    #[test]
    fn terminal_output_trim_failure_keeps_original_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        let lines: Vec<_> = (0..100)
            .map(|i| TerminalOutputRecord::raw(format!("line {i}"), ""))
            .collect();
        store.append_terminal_output_records("trim-failure", &lines);

        let path = dir.path().join("events").join("trim-failure.terminal");
        let original = fs::read(&path).unwrap();

        // A staging durability failure must leave the live transcript intact.
        let _fault = atomic_write::testing::install(|point, _| {
            assert_eq!(point, atomic_write::testing::SyncPoint::File);
            Err(std::io::Error::other("staging sync failed"))
        });

        store.trim_terminal_output("trim-failure", 50);

        assert_eq!(
            fs::read(&path).unwrap(),
            original,
            "a failed trim must leave the persisted transcript intact"
        );
    }

    #[test]
    fn terminal_output_reads_raw_records_and_legacy_lines() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_terminal_output_records(
            "raw-session",
            &[TerminalOutputRecord::raw("one", "\r\n")],
        );

        assert_eq!(
            store.read_terminal_output("raw-session", 10),
            vec![TerminalOutputRecord::raw("one", "\r\n")],
        );

        let legacy_path = store.terminal_output_path("legacy-session");
        fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        fs::write(legacy_path, "legacy line\n").unwrap();
        assert_eq!(
            store.read_terminal_output("legacy-session", 10),
            vec![TerminalOutputRecord::legacy("legacy line")],
        );
    }

    #[test]
    fn terminal_output_keeps_prefixed_json_in_legacy_history_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let path = store.terminal_output_path("legacy-prefix");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let legacy = format!(
            "{TERMINAL_OUTPUT_RECORD_PREFIX}{}",
            serde_json::to_string(&StoredTerminalOutputRecord {
                v: 1,
                text: "command output".into(),
                delimiter: "\n".into(),
            })
            .unwrap(),
        );
        fs::write(&path, format!("{legacy}\n")).unwrap();

        assert_eq!(
            store.read_terminal_output("legacy-prefix", 10),
            vec![TerminalOutputRecord::legacy(legacy)],
        );
    }

    #[test]
    fn terminal_output_persists_legacy_records_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_terminal_output_records(
            "legacy-record",
            &[TerminalOutputRecord::legacy("legacy record")],
        );

        assert_eq!(
            store.read_terminal_output("legacy-record", 10),
            vec![TerminalOutputRecord::raw("legacy record", "")],
        );
    }

    #[test]
    fn terminal_output_marker_does_not_consume_byte_budget() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let probe = TerminalOutputRecord::raw("", "");
        let text = "x".repeat(
            TERMINAL_OUTPUT_MAX_BYTES as usize - encode_terminal_output_record(&probe).len() - 1,
        );
        store.append_terminal_output_records(
            "byte-boundary",
            &[TerminalOutputRecord::raw(&text, "")],
        );

        assert_eq!(
            store.read_terminal_output("byte-boundary", 1),
            vec![TerminalOutputRecord::raw(text, "")],
        );
    }

    #[test]
    fn terminal_output_empty_session_returns_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let lines = store.read_terminal_output("nonexistent", 50);
        assert!(lines.is_empty());
    }

    #[test]
    fn terminal_output_read_keeps_oversized_dormant_file_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let path = store.terminal_output_path("dormant-session");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let payload = "x".repeat(1_024);
        let original = (0..1_500)
            .map(|index| format!("line-{index}-{payload}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        fs::write(&path, &original).unwrap();

        let replay = store.read_terminal_output("dormant-session", 3);

        assert_eq!(
            replay,
            vec![
                format!("line-1497-{payload}"),
                format!("line-1498-{payload}"),
                format!("line-1499-{payload}"),
            ],
        );
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn terminal_output_tail_keeps_only_newest_lines_before_byte_trimming() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.terminal");
        fs::write(&path, "zero\none\ntwo\nthree\nfour\n").unwrap();

        let tail = read_terminal_output_tail(&path, 3, 1_024).unwrap();

        assert!(tail.discarded);
        assert_eq!(
            tail.lines.into_iter().collect::<Vec<_>>(),
            vec!["two", "three", "four"],
        );
    }

    #[test]
    fn terminal_output_tail_prefers_byte_budget_over_line_count() {
        // Large records (as produced by the 64 KiB partial-persist cap) must
        // trim on byte budget even when well under the line-count limit.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.terminal");
        let big = "x".repeat(1024);
        fs::write(
            &path,
            (0..20).map(|_| big.as_str()).collect::<Vec<_>>().join("\n") + "\n",
        )
        .unwrap();

        let tail = read_terminal_output_tail(&path, 10_000, 10 * 1024).unwrap();
        assert!(
            tail.discarded,
            "byte budget should trim even though line count is far under max_lines"
        );
        let kept_bytes: u64 = tail.lines.iter().map(|l| l.len() as u64 + 1).sum();
        assert!(kept_bytes <= 10 * 1024);
    }

    #[test]
    fn terminal_size_round_trips_through_write_and_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        assert_eq!(store.read_terminal_size("no-size-yet"), None);

        store.write_terminal_size("sized-session", 120, 40);

        assert_eq!(store.read_terminal_size("sized-session"), Some((120, 40)));
    }

    #[test]
    fn terminal_size_treats_malformed_or_zero_content_as_absent() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let path = store.terminal_size_path("malformed-session");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        fs::write(&path, "not-a-size").unwrap();
        assert_eq!(store.read_terminal_size("malformed-session"), None);

        fs::write(&path, "0x40").unwrap();
        assert_eq!(store.read_terminal_size("malformed-session"), None);

        fs::write(&path, "120x0").unwrap();
        assert_eq!(store.read_terminal_size("malformed-session"), None);
    }

    #[test]
    fn clear_terminal_size_removes_only_the_size_sidecar_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_terminal_output_records(
            "clear-test",
            &[TerminalOutputRecord::raw("line kept after size clear", "")],
        );
        store.write_terminal_size("clear-test", 120, 40);
        let terminal_path = store.terminal_output_path("clear-test");
        assert!(terminal_path.exists());
        assert_eq!(store.read_terminal_size("clear-test"), Some((120, 40)));

        store.clear_terminal_size("clear-test");

        assert_eq!(store.read_terminal_size("clear-test"), None);
        // The terminal-output sidecar is untouched — only the size is cleared.
        assert!(terminal_path.exists());

        // Idempotent: clearing again (file already gone) is not an error and
        // does not touch the terminal output.
        store.clear_terminal_size("clear-test");
        store.clear_terminal_size("never-recorded");
        assert!(terminal_path.exists());
        assert_eq!(store.read_terminal_size("clear-test"), None);
    }

    #[test]
    fn terminal_output_tail_keeps_everything_under_both_budgets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.terminal");
        fs::write(&path, "short\nshort\nshort\nshort\nshort\n").unwrap();

        let tail =
            read_terminal_output_tail(&path, TERMINAL_OUTPUT_MAX_LINES, TERMINAL_OUTPUT_MAX_BYTES)
                .unwrap();

        assert!(!tail.discarded);
        assert_eq!(tail.lines.len(), 5);
    }

    #[test]
    fn terminal_output_line_limit_counts_legacy_records_and_excludes_only_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.terminal");
        for (content, limit, exceeds) in [
            ("", 0, false),
            ("one", 0, true),
            ("one\n", 1, false),
            ("one\ntwo", 1, true),
            ("one\ntwo\n", 2, false),
            ("\n\n", 1, true),
            ("\u{001e}orkworks-terminal-v1\n", 0, false),
            ("\u{001e}orkworks-terminal-v1\none\n", 1, false),
            ("\u{001e}orkworks-terminal-v1\none\ntwo", 1, true),
            ("\u{001e}orkworks-terminal-v1-extra\none\n", 1, true),
        ] {
            fs::write(&path, content).unwrap();
            assert_eq!(
                terminal_output_exceeds_line_limit(&path, limit),
                exceeds,
                "content={content:?}, limit={limit}"
            );
        }
        // A record spanning multiple read buffers must still count as one.
        fs::write(&path, format!("{}\ntwo", "x".repeat(128 * 1024))).unwrap();
        assert!(!terminal_output_exceeds_line_limit(&path, 2));
        assert!(terminal_output_exceeds_line_limit(&path, 1));
    }

    #[test]
    fn terminal_output_append_physically_trims_short_lines_over_line_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let lines: Vec<_> = (0..=TERMINAL_OUTPUT_MAX_LINES)
            .map(|i| TerminalOutputRecord::raw(format!("line-{i}"), ""))
            .collect();

        store.append_terminal_output_records("line-limited", &lines[..TERMINAL_OUTPUT_MAX_LINES]);
        store.append_terminal_output_records("line-limited", &lines[TERMINAL_OUTPUT_MAX_LINES..]);

        let path = dir.path().join("events").join("line-limited.terminal");
        assert!(fs::metadata(&path).unwrap().len() < TERMINAL_OUTPUT_MAX_BYTES);
        let persisted = fs::read_to_string(path).unwrap();
        let persisted: Vec<&str> = persisted.lines().collect();
        assert_eq!(persisted.len(), TERMINAL_OUTPUT_MAX_LINES * 3 / 4 + 1);
        assert_eq!(persisted.first(), Some(&TERMINAL_OUTPUT_FILE_MARKER));
        assert!(persisted.get(1).unwrap().contains("line-251"));
        assert!(persisted.last().unwrap().contains("line-1000"));
    }

    #[test]
    fn terminal_output_trim_enforces_byte_budget_for_large_records() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        // 20 records of ~64 KiB each (~1.25 MiB total) is far under the
        // 1,000-line cap but exceeds TERMINAL_OUTPUT_MAX_BYTES (1 MiB),
        // so only the byte budget can bound this on disk.
        let record_count = 20;
        let big_record = "x".repeat(64 * 1024);
        let lines: Vec<_> = (0..record_count)
            .map(|i| TerminalOutputRecord::raw(format!("{big_record}-{i}"), ""))
            .collect();
        store.append_terminal_output_records("big-session", &lines);

        store.trim_terminal_output("big-session", TERMINAL_OUTPUT_MAX_LINES);

        let path = dir.path().join("events").join("big-session.terminal");
        let on_disk_bytes = fs::metadata(&path).unwrap().len();
        assert!(
            on_disk_bytes <= TERMINAL_OUTPUT_MAX_BYTES,
            "on-disk terminal history ({on_disk_bytes} bytes) must respect the byte budget"
        );

        let remaining = store.read_terminal_output("big-session", TERMINAL_OUTPUT_MAX_LINES);
        assert!(
            remaining.len() < record_count,
            "byte budget should have dropped some of the {record_count} oversized records"
        );
        assert_eq!(
            remaining.last().unwrap(),
            &format!("{big_record}-{}", record_count - 1)
        );
    }

    #[test]
    fn terminal_output_trim_leaves_headroom_below_byte_ceiling() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());

        // Many small lines pushing well past the byte ceiling, simulating a
        // chatty session that keeps emitting output after trim first fires.
        let line = "y".repeat(200);
        let line_count = (TERMINAL_OUTPUT_MAX_BYTES as usize / line.len()) + 1000;
        let lines: Vec<_> = (0..line_count)
            .map(|i| TerminalOutputRecord::raw(format!("{line}-{i}"), ""))
            .collect();
        store.append_terminal_output_records("chatty-session", &lines);

        let path = dir.path().join("events").join("chatty-session.terminal");
        let on_disk_bytes = fs::metadata(&path).unwrap().len();
        assert!(
            on_disk_bytes <= TERMINAL_OUTPUT_TRIM_TARGET_BYTES,
            "trim should leave headroom below the byte ceiling so the next small \
             append doesn't immediately retrigger a full rewrite, got {on_disk_bytes} bytes"
        );
    }

    #[test]
    fn delete_session_removes_json_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = test_metadata("delete-me");
        store.write_session(&meta);
        assert!(store.read_session("delete-me").is_some());

        store.delete_session("delete-me").unwrap();
        assert!(store.read_session("delete-me").is_none());
    }

    #[test]
    fn delete_session_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        // Should not error if file doesn't exist
        assert!(store.delete_session("nonexistent").is_ok());
    }

    #[test]
    fn delete_events_removes_ndjson_and_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.append_event(
            "del-test",
            &Event {
                event_type: "session.created".into(),
                timestamp: "t1".into(),
                status: "creating".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        store.append_terminal_output_records(
            "del-test",
            &[
                TerminalOutputRecord::raw("line 1", ""),
                TerminalOutputRecord::raw("line 2", ""),
            ],
        );
        store.write_terminal_size("del-test", 120, 40);

        let ndjson_path = store.events_dir().join("del-test.ndjson");
        let terminal_path = store.events_dir().join("del-test.terminal");
        assert!(ndjson_path.exists());
        assert!(terminal_path.exists());
        assert_eq!(store.read_terminal_size("del-test"), Some((120, 40)));

        store.delete_events("del-test").unwrap();

        assert!(!ndjson_path.exists());
        assert!(!terminal_path.exists());
        assert_eq!(store.read_terminal_size("del-test"), None);
    }

    #[test]
    fn delete_events_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_terminal_size("del-test-idempotent", 100, 30);
        assert!(store.delete_events("del-test-idempotent").is_ok());
        assert!(store.delete_events("del-test-idempotent").is_ok());
        assert!(store.delete_events("nonexistent").is_ok());
    }

    #[test]
    fn merge_peon_inference_persists_provider_context() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("provider-context"));

        let inf = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: Some("still working".into()),
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            confidence: 0.9,
            detected_harness: None,
            detected_model: None,
            harness_session_id: None,
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };

        let provider = crate::providers::ProviderObservation {
            provider_id: "claude-code".into(),
            provider_label: "Claude Code".into(),
            provider_model: Some("sonnet".into()),
            provider_state: "healthy".into(),
        };

        store
            .merge_peon_inference("provider-context", &inf, "later", Some(&provider))
            .unwrap();

        let meta = store.read_session("provider-context").unwrap();
        assert_eq!(meta.provider_id.as_deref(), Some("claude-code"));
        assert_eq!(meta.provider_label.as_deref(), Some("Claude Code"));
        assert_eq!(meta.provider_model.as_deref(), Some("sonnet"));
        assert_eq!(meta.provider_state.as_deref(), Some("healthy"));
    }

    #[test]
    fn read_session_accepts_canonical_terminology_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        std::fs::create_dir_all(store.sessions_dir()).unwrap();

        let raw = serde_json::json!({
            "id": "canonical-fields",
            "label": "Canonical Fields",
            "workspace": "/tmp",
            "task": "",
            "harnessId": "opencode",
            "modelId": "deepseek/deepseek-reasoner",
            "cwd": "/tmp",
            "status": "running",
            "phase": "",
            "modelProviderId": "openrouter",
            "createdAt": "now",
            "lastActivity": "now",
            "metadataSource": "process",
            "metadataConfidence": 1.0
        });

        std::fs::write(
            store.sessions_dir().join("canonical-fields.json"),
            serde_json::to_string_pretty(&raw).unwrap(),
        )
        .unwrap();

        let meta = store.read_session("canonical-fields").unwrap();
        assert_eq!(meta.harness, "opencode");
        assert_eq!(meta.model, "deepseek/deepseek-reasoner");
        assert_eq!(meta.provider_id.as_deref(), Some("openrouter"));
    }

    #[test]
    fn read_session_normalizes_legacy_terminal_status_without_new_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        std::fs::create_dir_all(store.sessions_dir()).unwrap();

        let raw = serde_json::json!({
            "id": "legacy-ended",
            "label": "Legacy Ended",
            "workspace": "/tmp",
            "task": "",
            "harness": "",
            "model": "",
            "cwd": "/tmp",
            "status": "ended",
            "phase": "",
            "createdAt": "2026-06-28T09:00:00Z",
            "lastActivity": "2026-06-28T09:05:00Z",
            "metadataSource": "process",
            "metadataConfidence": 1.0
        });

        std::fs::write(
            store.sessions_dir().join("legacy-ended.json"),
            serde_json::to_string_pretty(&raw).unwrap(),
        )
        .unwrap();

        let meta = store.read_session("legacy-ended").unwrap();
        assert_eq!(meta.connectivity, "offline");
        assert_eq!(meta.terminal_outcome.as_deref(), Some("ended"));
    }

    #[test]
    fn read_session_quarantines_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("corrupt-read"));

        // Simulate a mid-write kill: truncated JSON left on disk.
        let path = store.sessions_dir().join("corrupt-read.json");
        std::fs::write(&path, "{\"id\": \"corrupt-read\", \"label\": \"Tru").unwrap();

        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::sync::Arc::new(log.reopen().unwrap()))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            assert!(store.read_session("corrupt-read").is_none());
        });
        let diagnostic = std::fs::read_to_string(log.path()).unwrap();
        assert!(diagnostic.contains("quarantined"), "{diagnostic}");
        assert!(!diagnostic.contains("corrupt-read"), "{diagnostic}");
        assert!(!diagnostic.contains(&dir.path().display().to_string()));
        assert!(
            !path.exists(),
            "corrupt session file must be quarantined, not left in place"
        );
        assert!(
            store
                .sessions_dir()
                .join("corrupt-read.json.corrupt")
                .exists(),
            "corrupt session file must be renamed to .corrupt so the loss is observable"
        );
    }

    #[test]
    fn read_all_sessions_skips_and_quarantines_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("healthy"));
        std::fs::write(
            store.sessions_dir().join("mangled.json"),
            "{\"id\": \"mangled\",",
        )
        .unwrap();

        let sessions = store.read_all_sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "healthy");
        assert!(!store.sessions_dir().join("mangled.json").exists());
        assert!(store.sessions_dir().join("mangled.json.corrupt").exists());
    }

    #[test]
    fn write_session_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("tmp-clean"));

        let leftovers: Vec<_> = std::fs::read_dir(store.sessions_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) != Some("json"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "atomic write must not leave temp files: {leftovers:?}"
        );
        assert_eq!(store.read_session("tmp-clean").unwrap().id, "tmp-clean");
    }

    #[test]
    fn try_write_session_reports_failure_when_sessions_dir_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        // A file squatting on the sessions dir path makes create_dir_all fail.
        std::fs::write(store.sessions_dir(), "not a directory").unwrap();

        assert!(store.try_write_session(&test_metadata("doomed")).is_err());
    }

    #[test]
    fn merge_agent_attention_signal_reports_persist_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("att-fail"));
        // A test-only staging failure marker makes the atomic write fail
        // while the session itself remains readable.
        std::fs::create_dir_all(store.sessions_dir().join("att-fail.json.write-blocked")).unwrap();

        let result = store.merge_agent_attention_signal_with_plan(
            "att-fail",
            "waiting_for_input",
            Some("not persisted"),
            &PlanPathUpdate::Unchanged,
            "now",
            "agent",
            1.0,
            false,
        );
        assert_eq!(result, AttentionMergeResult::PersistFailed);
        // The stored metadata must not claim the signal landed.
        let meta = store.read_session("att-fail").unwrap();
        assert_eq!(meta.observed_status, None);
        assert!(store.read_events("att-fail").is_empty());
    }

    #[test]
    fn attention_checkpoint_append_failure_does_not_commit_signal_or_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let prior_owner = store
            .try_write_session_owned(&test_metadata("att-event-fail"))
            .unwrap()
            .unwrap();
        let session_path = store.sessions_dir().join("att-event-fail.json");
        let before = std::fs::read(&session_path).unwrap();
        std::fs::write(store.events_dir(), "not a directory").unwrap();

        let result = store.merge_agent_attention_signal_with_plan(
            "att-event-fail",
            "waiting_for_input",
            Some("checkpoint not persisted"),
            &PlanPathUpdate::Unchanged,
            "now",
            "agent",
            1.0,
            false,
        );

        assert_eq!(result, AttentionMergeResult::PersistFailed);
        assert_eq!(std::fs::read(&session_path).unwrap(), before);
        let meta = store.read_session("att-event-fail").unwrap();
        assert_eq!(meta.observed_status, None);
        assert_eq!(meta.metadata_source, "process");
        assert_eq!(meta.summary, None);
        assert!(store.session_writes.lock().unwrap()["att-event-fail"].owns(&prior_owner.write));
        assert!(std::fs::read_dir(store.sessions_dir())
            .unwrap()
            .all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".orkworks-write-")
            }));
    }

    #[test]
    fn peon_checkpoint_append_failure_keeps_committed_inference() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("peon-event-fail"));
        std::fs::write(store.events_dir(), "not a directory").unwrap();

        assert!(store
            .merge_peon_inference(
                "peon-event-fail",
                &peon_inference_with_summary(Some("checkpoint not persisted"), 0.9),
                "now",
                None,
            )
            .is_ok());
    }

    #[test]
    fn merge_peon_inference_reports_persist_failure() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        store.write_session(&test_metadata("peon-fail"));
        std::fs::create_dir_all(store.sessions_dir().join("peon-fail.json.write-blocked")).unwrap();

        let inf: crate::peon::PeonInference = serde_json::from_str(
            r#"{"status":"working","summary":"not persisted","confidence":0.9}"#,
        )
        .unwrap();
        assert!(store
            .merge_peon_inference("peon-fail", &inf, "now", None)
            .is_err());
        assert!(store.read_events("peon-fail").is_empty());
    }
}

pub(crate) mod replay_cleanup;

#[cfg(test)]
mod workspace_memory_tests;
