pub(crate) mod ending_completion;
pub(crate) mod harness_reporting;
pub(crate) mod hook_observation;
pub(crate) mod identity_completion;
mod input_submission_scope;
pub(crate) mod metadata_access;
mod recommendation_delivery;
pub(crate) mod research_bridge;
pub(crate) mod worktree_transfer;

#[cfg(test)]
#[path = "session_application/ending_history_tests.rs"]
mod ending_history_tests;
#[cfg(test)]
#[path = "session_application/erasure_recovery_tests.rs"]
mod erasure_recovery_tests;

#[path = "branch_documents_application.rs"]
mod branch_documents_application;

#[path = "session_actions.rs"]
pub(crate) mod session_actions;

use crate::metadata::attention_mutations::PromptStatus;
use crate::metadata::attention_mutations::{AttentionEffect, AttentionMutation};
use crate::metadata::internal_mutations::PeonPolicy;
use crate::metadata::lifecycle_mutations::{TerminalStatus, TransitionStatus};
use crate::metadata::session_storage::SessionStorage;
use crate::metadata::session_transactions::{SessionTransactionError, WriteScope};
use crate::plan_handoff::{
    normalize_reported_plan_path, resolve_openable_plan_reference,
    resolve_printed_plan_path_with_home,
};
use crate::runtime::observed_status::apply_live_attention_fields;
use crate::runtime::peon_runtime::{AttemptContextView, PeonOutputCaptureIdentity};
use crate::session_types::{MemoryState, SessionInfo};
use crate::session_view::{connectivity_for_status, terminal_outcome_for_status};
use crate::taskmaster::completion::CompletionMutationRequest;
use crate::taskmaster::{
    project_parent_evidence, Recommendation, RecommendationStatus, RecommendationType,
};
use crate::workspace_runtime::parse_hook_observed_at;
use crate::workspace_runtime::{iso_now, orkworks_global_dir, WorkspaceIdentity, WorkspaceLease};
use crate::{git, metadata, migration, AppState, WorkspaceState};
use crate::{harness, peon, SessionHandle};
use portable_pty::PtySize;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

fn metadata_transaction_error(error: SessionTransactionError) -> SessionError {
    match error {
        SessionTransactionError::Conflict => SessionError::Conflict,
        SessionTransactionError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
            SessionError::NotFound
        }
        SessionTransactionError::Io(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            SessionError::Conflict
        }
        SessionTransactionError::Io(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
            SessionError::EmptyBadRequest
        }
        SessionTransactionError::Io(_) => SessionError::Internal("application operation failed"),
    }
}

fn workspace_memory_error(error: std::io::Error) -> SessionError {
    if error.kind() == std::io::ErrorKind::WouldBlock {
        SessionError::Conflict
    } else {
        tracing::warn!(error_kind = ?error.kind(), "workspace memory operation failed");
        SessionError::Internal("workspace memory operation failed")
    }
}

fn session_records_unavailable(error: std::io::Error) -> SessionError {
    tracing::error!(error_kind = ?error.kind(), "JSON session records are unavailable");
    SessionError::Internal("session records are unavailable")
}

static PENDING_RECOMMENDATION_DELIVERIES: OnceLock<Mutex<HashSet<(PathBuf, String)>>> =
    OnceLock::new();

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkippedEntry {
    pub(crate) id: String,
    pub(crate) status: RecommendationStatus,
}

fn pending_recommendation_deliveries() -> &'static Mutex<HashSet<(PathBuf, String)>> {
    PENDING_RECOMMENDATION_DELIVERIES.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Clone)]
struct RecommendationDeliveryWorkspace {
    path: PathBuf,
    lease: Option<Weak<WorkspaceLease>>,
    store_instance: u64,
}

impl RecommendationDeliveryWorkspace {
    fn capture(workspace: &WorkspaceState) -> Self {
        Self {
            path: workspace.path.clone(),
            lease: workspace.lease.as_ref().map(Arc::downgrade),
            store_instance: workspace.workflow_observations.instance_id(),
        }
    }

    fn matches(&self, workspace: &WorkspaceState) -> bool {
        self.path == workspace.path
            && match (&self.lease, &workspace.lease) {
                (Some(expected), Some(current)) => expected
                    .upgrade()
                    .is_some_and(|expected| Arc::ptr_eq(&expected, current)),
                (None, None) => {
                    self.store_instance == workspace.workflow_observations.instance_id()
                }
                _ => false,
            }
    }
}

struct RecommendationDeliveryTarget {
    #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
    trial: Option<crate::taskmaster::orklore_trial::Ticket>,
    session_id: String,
    runtime_identity: crate::runtime::session_runtime::RuntimeIdentity,
    control_tx: tokio::sync::mpsc::Sender<crate::runtime::session_runtime::RuntimeCommand>,
    workspace: RecommendationDeliveryWorkspace,
}

fn completion_summary(recommendation: &Recommendation, summary: Option<String>) -> String {
    if recommendation
        .assessment
        .as_ref()
        .is_some_and(|provenance| provenance.access_redacted)
    {
        "Taskmaster fix completed.".into()
    } else {
        summary.unwrap_or_else(|| "Taskmaster fix completed.".into())
    }
}

struct RecommendationDeliveryGuard((PathBuf, String));

impl RecommendationDeliveryGuard {
    fn new(workspace_path: &Path, recommendation_id: &str) -> Self {
        let key = (workspace_path.to_path_buf(), recommendation_id.to_string());
        pending_recommendation_deliveries()
            .lock()
            .expect("pending recommendation lock poisoned")
            .insert(key.clone());
        Self(key)
    }
}

impl Drop for RecommendationDeliveryGuard {
    fn drop(&mut self) {
        pending_recommendation_deliveries()
            .lock()
            .expect("pending recommendation lock poisoned")
            .remove(&self.0);
    }
}

pub(crate) fn recommendation_delivery_in_flight(
    workspace_path: &Path,
    recommendation_id: &str,
) -> bool {
    pending_recommendation_deliveries()
        .lock()
        .expect("pending recommendation lock poisoned")
        .contains(&(workspace_path.to_path_buf(), recommendation_id.to_string()))
}

#[cfg(test)]
pub(crate) fn recommendation_delivery_in_flight_id(recommendation_id: &str) -> bool {
    pending_recommendation_deliveries()
        .lock()
        .expect("pending recommendation lock poisoned")
        .iter()
        .any(|(_, pending_id)| pending_id == recommendation_id)
}

pub(crate) fn recommendation_deliveries_in_flight_for_workspace(
    workspace_path: &Path,
) -> HashSet<String> {
    pending_recommendation_deliveries()
        .lock()
        .expect("pending recommendation lock poisoned")
        .iter()
        .filter_map(|(path, id)| (path == workspace_path).then(|| id.clone()))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SessionError {
    StartupFailed(crate::startup_failure::StartupFailure),
    BadRequest(&'static str),
    BadRequestOwned(String),
    EmptyBadRequest,
    Accepted,
    Conflict,
    ConflictWithMessage(&'static str),
    ConflictOwned(String),
    NotFound,
    CleanupIncomplete {
        record_removed: bool,
    },
    /// The session is deleted; removing its files is retried later.
    DeletionPending(Option<session_actions::PreservedWorktreeNotice>),
    Internal(&'static str),
}

#[derive(Debug)]
pub(crate) enum WorkflowObservationPersistenceError {
    NoWorkspace,
    /// The store or the evidence files could not answer. The report may be sent again.
    Unavailable,
    SessionNotInWorkspace,
    Record(crate::workflow_observations::RecordError),
}

#[derive(Debug)]
pub(crate) enum RecommendationDismissError {
    Conflict,
    Store(crate::taskmaster::store::StoreError),
}

#[derive(Debug)]
pub(crate) enum RecommendationQueryError {
    Conflict,
    Store(crate::taskmaster::store::StoreError),
}

#[derive(Debug)]
pub(crate) enum RecommendationAcceptError {
    Conflict,
    SessionNotFound,
    Store(crate::taskmaster::store::StoreError),
}

#[derive(Debug)]
pub(crate) enum RecommendationCompleteError {
    Conflict,
    Store(crate::taskmaster::store::StoreError),
}

#[derive(Debug)]
pub(crate) enum RecommendationPacketError {
    Conflict,
    Store(crate::taskmaster::store::StoreError),
}

const MAX_ACTIVE_HARNESS_IDS: usize = 64;

pub(crate) struct WorkspaceSnapshot {
    pub(crate) canonical_path: String,
    pub(crate) repo_root: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) dirty: Option<bool>,
    pub(crate) last_active_session_id: Option<String>,
    pub(crate) active_harness_ids: Vec<String>,
    pub(crate) active_harness_revision: u64,
    pub(crate) integration_cleanup_keys:
        std::collections::BTreeSet<crate::harness::integration::IntegrationKey>,
    /// Its sessions are in SQLite, so ended ones are read as pages.
    pub(crate) is_sql: bool,
}

/// An activated workspace's owners, prepared before the projection fence and
/// adopted under it. Only the feature-gated opener constructs one, so packaged
/// builds always take the JSON path below.
#[cfg_attr(not(any(test, feature = "sqlite-activation")), allow(dead_code))]
pub(crate) struct ActivatedStorage {
    pub(crate) store: Arc<crate::session_store::SessionStore>,
    pub(crate) workflow_observations: crate::workflow_observations::WorkflowObservationStore,
    pub(crate) recommendation_store: crate::taskmaster::store::RecommendationStore,
    pub(crate) lease: Arc<WorkspaceLease>,
    /// Recorded as running but not ended while preparing. Adoption keeps only
    /// those without a live runtime; the rest end on their own.
    #[cfg(any(test, feature = "sqlite-activation"))]
    pub(crate) unsettled: Arc<std::sync::Mutex<Vec<sql_writes::activated::OrphanCandidate>>>,
    /// These are the current workspace's own owners, not a fresh opening.
    pub(crate) reused: bool,
}

const WORKSPACE_OPEN_INTERRUPTED: SessionError =
    SessionError::Internal("workspace opening was interrupted");

pub(crate) fn storage_unavailable() -> SessionError {
    tracing::error!("workspace storage cannot be opened");
    SessionError::Internal("workspace storage requires a compatible OrkWorks version or recovery")
}

struct NormalizedWorkspaceMemory {
    last_active_session_id: Option<String>,
    active_harness_ids: Vec<String>,
    active_harness_revision: u64,
    integration_cleanup_keys:
        std::collections::BTreeSet<crate::harness::integration::IntegrationKey>,
}

type WorkspaceIdentitySnapshot = (
    Arc<metadata::session_reader::SessionReader>,
    Option<Arc<WorkspaceLease>>,
);

fn workspace_state_unchanged(
    before: &Option<WorkspaceIdentitySnapshot>,
    current: Option<&WorkspaceState>,
) -> bool {
    match (before, current) {
        (None, None) => true,
        (Some((reader, lease)), Some(ws)) => {
            Arc::ptr_eq(reader, &ws.metadata.session_reader())
                && match (lease, &ws.lease) {
                    (None, None) => true,
                    (Some(old), Some(current)) => Arc::ptr_eq(old, current),
                    _ => false,
                }
        }
        _ => false,
    }
}

pub(crate) struct OutputRecencyTarget {
    pub(crate) id: String,
    pub(crate) generation: crate::runtime::session_runtime::RuntimeGeneration,
    pub(crate) reader: Arc<metadata::session_reader::SessionReader>,
}

pub(crate) struct SessionApplication {
    state: Arc<AppState>,
    unverified_advice_view: bool,
    #[cfg(test)]
    fixture_codex_reporter_home: Option<PathBuf>,
}

pub(crate) struct PromptAuthorityRevokeSnapshot {
    workspace_path: PathBuf,
    targets: Vec<(String, String, String)>,
}

fn ensure_recommendation_handoff_contract(
    prompt: String,
    recommendation: &Recommendation,
) -> String {
    let mut prompt = prompt.trim_end_matches('\r').to_string();
    if !prompt.contains(&recommendation.id) {
        prompt.push_str(&format!(
            "\n\nTaskmaster recommendation ID: {}. Keep this ID in the work context and use it when reporting completion.",
            recommendation.id
        ));
    }
    let recommendation_route = format!("GET /taskmaster/recommendations/{}", recommendation.id);
    let completion_route = format!(
        "POSTing to /taskmaster/recommendations/{}/complete",
        recommendation.id
    );
    if !prompt.contains(&recommendation_route)
        || !prompt.contains("working-on-recommendation")
        || !prompt.contains(&completion_route)
    {
        prompt.push_str(&format!(
            "\n\nTaskmaster handoff requirements: before acting, read the authoritative recommendation from {recommendation_route} with Authorization: Bearer $ORKWORKS_REPORT_TOKEN. Follow the repository skill `working-on-recommendation` and inspect its source sessions. Work only in the current session. After acting, verify the change, then report completion by {completion_route} with Authorization: Bearer $ORKWORKS_REPORT_TOKEN and an optional JSON summary. Do not mark the recommendation complete before verification."
        ));
    }
    format!("{prompt}\r")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorktreeMode {
    Current,
    New,
}

#[derive(Default)]
pub(crate) struct CreateSessionCommand {
    pub(crate) terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
    pub(crate) initial_images: Vec<crate::image_context::ImageInput>,
    pub(crate) expected_workspace_path: Option<String>,
    pub(crate) harness_id: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) initial_prompt: Option<String>,
    pub(crate) worktree_mode: Option<WorktreeMode>,
    pub(crate) base_ref: Option<String>,
    pub(crate) continuation_lineage: Option<metadata::ContinuationLineage>,
}

pub(crate) struct AttentionSignal {
    pub(crate) status: String,
    pub(crate) message: Option<String>,
    pub(crate) plan_path: metadata::PlanPathUpdate,
    pub(crate) observed_at: Option<String>,
    pub(crate) cwd: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) event: Option<String>,
    pub(crate) hook_fingerprint: Option<String>,
    pub(crate) report_token: Option<String>,
}

fn opencode_event_allows_status(event: &str, status: &str) -> bool {
    match event {
        // `session.capture` is the reporter's normalized name for the
        // capture-time attention POST (the first session-scoped event, or a
        // defensive `session.created` re-capture — no dedicated V2 event
        // was observed for session creation in OpenCode 2 run mode).
        "session.capture" => status == "idle",
        "session.step.started" => status == "working",
        "session.execution.succeeded"
        | "session.execution.failed"
        | "session.execution.interrupted" => status == "idle",
        "permission.asked" | "question.asked" | "form.created" => status == "waiting_for_input",
        "permission.replied" | "question.replied" | "question.rejected" | "form.replied"
        | "form.cancelled" => {
            matches!(status, "waiting_for_input" | "working" | "idle")
        }
        _ => false,
    }
}

/// Antigravity hooks report only turn boundaries: every model call is
/// `PreInvocation` (working) and the turn ends at one fully idle `Stop`.
/// Session identity, tool events and `PostInvocation` never carry attention,
/// and Needs You is not a hook signal.
fn antigravity_event_allows_status(event: &str, status: &str) -> bool {
    matches!(
        (event, status),
        ("PreInvocation", "working") | ("Stop", "idle")
    )
}

/// The harness whose live session may use a source's report-token authority.
fn token_hook_harness(source: Option<&str>) -> Option<&'static str> {
    match source {
        Some("opencode_hook") => Some("opencode"),
        Some("antigravity_hook") => Some("antigravity"),
        _ => None,
    }
}

fn hook_event_allows_status(harness: &str, event: &str, status: &str) -> bool {
    match harness {
        "opencode" => opencode_event_allows_status(event, status),
        "antigravity" => antigravity_event_allows_status(event, status),
        _ => false,
    }
}

pub(crate) struct DebugAttentionSignal {
    pub(crate) attention: String,
    pub(crate) message: Option<String>,
}

pub(crate) enum DebugHintMutation {
    Preserve,
    Clear,
    Set(String),
}

/// The normalized input to the shared attention merge operation. Callers own
/// transport validation and policy-specific cleanup; this operation owns the
/// workspace → sessions critical section and keeps the two stores in sync.
pub(crate) struct AttentionMergeSignal {
    pub(crate) session_id: String,
    pub(crate) observed_status: String,
    pub(crate) message: Option<String>,
    pub(crate) plan_path: metadata::PlanPathUpdate,
    pub(crate) timestamp: String,
    pub(crate) source: String,
    pub(crate) confidence: f64,
    pub(crate) observed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) hook_receipt_sequence: Option<u64>,
    pub(crate) reject_stale_observed_at: bool,
    pub(crate) update_hook_timestamp: bool,
    pub(crate) clear_pending_work_signal: bool,
    pub(crate) require_alive: bool,
    pub(crate) activate_work_hook: bool,
    pub(crate) opencode_authority: Option<OpenCodeReportAuthority>,
    pub(crate) debug_hint_mutation: Option<DebugHintMutation>,
}

impl AttentionMergeSignal {
    fn merge_source(&self) -> &str {
        match self.opencode_authority.as_ref().map(|a| a.harness) {
            Some("antigravity") => "antigravity_hook",
            Some(_) => "opencode_hook",
            None => &self.source,
        }
    }
}

/// Report-token authority for hook sources whose harness has no installed
/// prompt contract (OpenCode and Antigravity). `harness` is the one live
/// session harness the report was validated against.
pub(crate) struct OpenCodeReportAuthority {
    harness: &'static str,
    token: String,
    runtime_identity: crate::runtime::session_runtime::RuntimeIdentity,
    attention_reason: Option<crate::session_types::AttentionReason>,
}

pub(crate) struct PlanSelection {
    pub(crate) printed_path: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanSelectionResult {
    kind: Option<crate::branch_documents::DocumentKind>,
    selection_id: Option<String>,
    branch: Option<String>,
}

pub(crate) struct PeonObservationOutputRange {
    pub(crate) runtime_instance_id: String,
    pub(crate) run_generation: u64,
    pub(crate) first_revision: u64,
    pub(crate) last_revision: u64,
}

pub(crate) struct PeonObservationRecordResult {
    pub(crate) accepted_observation: bool,
    pub(crate) output_range_completed: bool,
}

pub(crate) struct PeonInferencePersistenceResult {
    pub(crate) inference_persisted: bool,
    pub(crate) permanent_hold: bool,
    pub(crate) label_update: Option<(String, u64)>,
    pub(crate) workspace_path: Option<PathBuf>,
}

pub(crate) struct FinalPeonScanResult {
    pub(crate) should_finalize: bool,
    pub(crate) observation_accepted: bool,
    pub(crate) metadata: Option<metadata::SessionMetadata>,
}

pub(crate) struct TerminalOutputQuery {
    pub(crate) lines: Vec<metadata::TerminalOutputRecord>,
    pub(crate) size: Option<(u16, u16)>,
}

pub(crate) struct SummaryLogQueryEntry {
    pub(crate) timestamp: String,
    pub(crate) summary: String,
    pub(crate) source: String,
    pub(crate) confidence: Option<f64>,
    pub(crate) recommendation_id: Option<String>,
}

fn is_placeholder_label(label: &str, id: &str) -> bool {
    label == crate::session_types::placeholder_label(id)
}

fn refresh_rollup_parent_projection(
    parent: &mut Recommendation,
    members: &[Recommendation],
    now: &str,
) {
    let all_evidence = members
        .iter()
        .flat_map(|member| member.evidence.clone())
        .collect::<Vec<_>>();
    let projected_evidence = project_parent_evidence(&all_evidence);
    let mut source_session_ids = members
        .iter()
        .flat_map(|member| {
            member.source_session_ids.iter().cloned().chain(
                member
                    .evidence
                    .iter()
                    .map(|evidence| evidence.session_id.clone()),
            )
        })
        .collect::<Vec<_>>();
    source_session_ids.sort();
    source_session_ids.dedup();
    let priority = all_evidence
        .iter()
        .map(|evidence| evidence.reported_impact)
        .max()
        .unwrap_or(parent.priority);
    let confidence = if all_evidence
        .iter()
        .all(|evidence| evidence.confidence >= 0.8)
    {
        crate::taskmaster::RecommendationConfidence::High
    } else {
        crate::taskmaster::RecommendationConfidence::Medium
    };
    let observation_ids = projected_evidence
        .iter()
        .map(|evidence| evidence.observation_id.clone())
        .collect::<Vec<_>>();

    parent.evidence = projected_evidence;
    parent.source_session_ids = source_session_ids.clone();
    parent.priority = priority;
    parent.confidence = confidence;
    parent.updated_at = now.to_string();
    parent.workflow_improvement.observation_ids = observation_ids;
    parent.workflow_improvement.recurrence_count = all_evidence.len();
    parent.workflow_improvement.affected_session_ids = source_session_ids;
    parent.workflow_improvement.impact = priority;
}

// Serializes authoritative terminal-transition writes and best-effort live
// resize writes together. The operation re-reads the current runtime size
// under the sessions lock and checks the lifecycle while holding the shared
// write lock, so a deferred live resize cannot overwrite a final write with a
// stale snapshot.
static TERMINAL_SIZE_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

mod attention_override;
mod plan_paths;
pub(crate) mod saved_record;
pub(crate) mod sql_actions;
#[cfg(test)]
pub(crate) use sql_actions::tests as sql_actions_fixture;
mod sql_attention;
#[cfg(test)]
pub(crate) use sql_attention::tests as sql_fixture;
mod sql_descriptive;
mod sql_evidence;
mod sql_lifecycle;
mod sql_recommendations;
use saved_record::{record_in, Lent, ReadFailure, SavedRecord};
use sql_evidence::record_agent_evidence_sql;
pub(crate) use sql_lifecycle::{is_saved_in_sql, EXIT_GRACE};
use sql_lifecycle::{PendingCreation, SavedSession};
use sql_recommendations::storage_failed;
mod sql_runtime;
use plan_paths::{PlanChange, PlanLocation};
pub(crate) use sql_attention::InputTopic;
pub(crate) mod sql_writes;
pub(crate) use attention_override::{AttentionOverrideAction, ManualAttention};
mod titles;
pub(crate) use titles::TitleAction;

fn may_time_out(handle: &SessionHandle) -> bool {
    let info = &handle.info;
    info.status == "running"
        && info.lifecycle == "alive"
        && info.lifecycle_phase == "active"
        && !handle.active_work_hook
        && !handle
            .runtime
            .claude_background
            .active(std::time::Instant::now())
        && !handle.runtime.terminal_status_active
        && !handle.runtime.claude_native
        && info.harness_id.as_deref().or(info.harness.as_deref()) != Some("antigravity")
        && matches!(info.observed_status.as_deref(), None | Some("working"))
}

fn persist_peon_input_label_metadata(
    workspace: Option<&crate::WorkspaceState>,
    session_id: &str,
    label: &str,
    from_initial_prompt: bool,
    contextual: bool,
) -> Option<bool> {
    let Some(workspace) = workspace else {
        return (!from_initial_prompt).then_some(false);
    };
    match workspace
        .metadata
        .apply_attention(session_id, || AttentionMutation::PeonInputLabel {
            label: label.into(),
            from_initial_prompt,
            contextual,
        })
        .map(|(saved, _)| saved)
    {
        Ok(Some(_)) => Some(true),
        Ok(None) => None,
        Err(SessionTransactionError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            (!from_initial_prompt).then_some(false)
        }
        Err(_) => None,
    }
}

/// Where the sessions step of a transition leaves the blocking task.
enum HandleTransition {
    /// Generation or lifecycle matches forbid continuing the whole transition.
    Aborted,
    /// No handle for the id and no expected generation pinned.
    Missing,
    /// The live handle absorbed the transition and stays authoritative.
    Applied {
        resume: (Option<harness::ResumeMemory>, Option<String>),
        entered_running: bool,
        already_ending: bool,
    },
}

/// What the live session made of a status.
struct StatusChange {
    /// `None` without a live session.
    handle_decision: Option<bool>,
    resume: (Option<harness::ResumeMemory>, Option<String>),
    already_ending: bool,
}

/// Where the persisted metadata step leaves the blocking task.
enum PersistOutcome {
    /// The durable metadata now carries the transition.
    Applied,
    /// No durable session for the id; the transition must abort.
    NoSession,
    /// Persistence failed after the live mutation; keep the live transition.
    SoftError(SessionTransactionError, bool),
}

/// Whether the retryable sessions re-lookup should retry or abort the task.
enum PhaseCheck {
    Retry,
    Abort,
}

impl SessionApplication {
    pub(crate) fn new(state: Arc<AppState>) -> Self {
        Self {
            state,
            unverified_advice_view: false,
            #[cfg(test)]
            fixture_codex_reporter_home: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_fixture_codex_reporter_home(mut self, home: &Path) -> Self {
        self.fixture_codex_reporter_home = Some(home.to_path_buf());
        self
    }

    pub(crate) fn with_unverified_advice_view(mut self) -> Self {
        self.unverified_advice_view = true;
        self
    }

    fn require_advice_view(
        &self,
        item: &crate::taskmaster::Recommendation,
    ) -> Result<(), crate::taskmaster::store::StoreError> {
        if !self.unverified_advice_view && crate::taskmaster::is_unverified_improvement(item) {
            return Err(crate::taskmaster::store::StoreError::GraphInvariant(
                "protocol_upgrade_required".into(),
            ));
        }
        Ok(())
    }

    /// Evaluates the current workspace's workflow evidence and persists the
    /// resulting recommendations while holding the workspace lock.
    pub(crate) fn refresh_workflow_recommendations(&self) {
        self.refresh_workflow_recommendations_matching(None);
    }

    pub(crate) fn refresh_captured_workflow_recommendations(
        &self,
        instance: u64,
        generation: u64,
        lease: Arc<WorkspaceLease>,
    ) {
        self.refresh_workflow_recommendations_matching(Some((instance, generation, lease)));
    }

    fn refresh_workflow_recommendations_matching(
        &self,
        expected: Option<(u64, u64, Arc<WorkspaceLease>)>,
    ) {
        let is_expected = |workspace: &WorkspaceState| {
            expected
                .as_ref()
                .is_none_or(|(instance, generation, lease)| {
                    workspace.workflow_observations.instance_id() == *instance
                        && workspace.workflow_observations.evaluation_generation() == *generation
                        && workspace
                            .lease
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, lease))
                })
        };
        if let Some(writes) = self.sql_writes() {
            return self.refresh_recommendations_sql(&writes, is_expected);
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref().filter(|ws| is_expected(ws)) else {
            return;
        };
        let Ok(observations) = workspace.workflow_observations.workspace_observations() else {
            return;
        };
        Self::evaluate_workflow_evidence(workspace, &observations);
    }

    fn evaluate_workflow_evidence(
        workspace: &WorkspaceState,
        observations: &[crate::workflow_observations::WorkflowObservation],
    ) {
        let Ok((existing, existing_hashes)) = workspace.recommendation_store.list_with_hashes()
        else {
            return;
        };
        let now = chrono::Utc::now().to_rfc3339();
        let proposals = crate::taskmaster::evaluate_workflow_improvements(
            observations,
            &existing,
            &workspace.path.display().to_string(),
            &now,
        );
        let existing_by_id = existing
            .iter()
            .cloned()
            .map(|recommendation| (recommendation.id.clone(), recommendation))
            .collect::<BTreeMap<_, _>>();
        let mut next = existing_by_id.clone();
        let mut expected = BTreeMap::new();
        let mut changed_parent_ids = BTreeSet::new();
        for proposal in proposals {
            let changed = existing_by_id.get(&proposal.id) != Some(&proposal);
            if changed {
                expected.insert(
                    proposal.id.clone(),
                    existing_by_id.get(&proposal.id).and_then(|recommendation| {
                        existing_hashes.get(&recommendation.id).cloned()
                    }),
                );
                if let Some(parent_id) = proposal.rolled_up_by.as_deref() {
                    changed_parent_ids.insert(parent_id.to_string());
                }
            }
            next.insert(proposal.id.clone(), proposal);
        }
        for parent_id in changed_parent_ids {
            let Some(parent) = next.get(&parent_id).cloned() else {
                continue;
            };
            if parent.status != RecommendationStatus::Proposed {
                continue;
            }
            let Some(members) = parent
                .rollup_member_ids
                .iter()
                .map(|member_id| next.get(member_id).cloned())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let mut refreshed = parent;
            refresh_rollup_parent_projection(&mut refreshed, &members, &now);
            expected.insert(
                refreshed.id.clone(),
                existing_by_id
                    .get(&refreshed.id)
                    .and_then(|recommendation| existing_hashes.get(&recommendation.id).cloned()),
            );
            next.insert(refreshed.id.clone(), refreshed);
        }
        if expected.is_empty() {
            return;
        }
        if let Err(error) = workspace
            .recommendation_store
            .apply_recommendation_graph_transaction(
                &expected,
                &next.into_values().collect::<Vec<_>>(),
            )
        {
            tracing::warn!(%error, "failed to persist Taskmaster recommendations");
        }
    }

    /// Executes the bulk dismissal an accepted cleanup card proposes. Every
    /// entry whose current record is still `Proposed` is dismissed through the
    /// same watermark transformation as `store::dismiss` (reason
    /// `audit:<first-criterion>@<cleanup-card-id>` from the audited list, with
    /// no re-classification); an entry changed since the audit is skipped and
    /// reported rather than aborting the batch. The cleanup card itself
    /// transitions `Proposed` → `Completed` inside the same atomic graph
    /// transaction; a persistence failure leaves it `Proposed`.
    pub(crate) fn accept_cleanup_recommendation(
        &self,
        id: &str,
    ) -> Result<Option<(Recommendation, Vec<SkippedEntry>)>, crate::taskmaster::store::StoreError>
    {
        use crate::taskmaster::store::StoreError;

        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return Ok(None);
        };
        let now = chrono::Utc::now().to_rfc3339();
        let (existing, existing_hashes) = workspace.recommendation_store.list_with_hashes()?;
        let Some(card) = existing
            .iter()
            .find(|recommendation| recommendation.id == id)
            .cloned()
        else {
            return Ok(None);
        };
        if card.recommendation_type != RecommendationType::Cleanup
            || card.status != RecommendationStatus::Proposed
            || card.audit.is_none()
        {
            return Err(StoreError::InvalidTransition);
        }
        let audit = card.audit.as_ref().unwrap();
        let mut skipped = Vec::new();
        let mut next = existing;
        let mut expected = BTreeMap::new();
        for entry in &audit.entries {
            let Some(current) = next.iter().position(|record| record.id == entry.id) else {
                return Err(StoreError::InvalidTransition);
            };
            if next[current].status != RecommendationStatus::Proposed {
                skipped.push(SkippedEntry {
                    id: next[current].id.clone(),
                    status: next[current].status,
                });
                continue;
            }
            let criterion = entry
                .criteria
                .first()
                .map(|criterion| criterion.key())
                .ok_or(StoreError::InvalidTransition)?;
            let dismissed = crate::taskmaster::store::dismissed_record(
                next[current].clone(),
                &now,
                Some(format!("audit:{}@{}", criterion, card.id)),
            );
            expected.insert(
                dismissed.id.clone(),
                existing_hashes.get(&dismissed.id).cloned(),
            );
            next[current] = dismissed;
        }
        let mut completed_card = card.clone();
        completed_card.status = RecommendationStatus::Completed;
        completed_card.updated_at = now.clone();
        expected.insert(
            completed_card.id.clone(),
            existing_hashes.get(&completed_card.id).cloned(),
        );
        let card_index = match next
            .iter()
            .position(|record| record.id == completed_card.id)
        {
            Some(index) => index,
            None => return Err(StoreError::InvalidTransition),
        };
        next[card_index] = completed_card.clone();
        workspace
            .recommendation_store
            .apply_recommendation_graph_transaction(&expected, &next)?;
        Ok(Some((completed_card, skipped)))
    }

    pub(crate) fn list_recommendations(
        &self,
    ) -> Result<
        (
            Vec<crate::taskmaster::Recommendation>,
            Vec<crate::workflow_observations::ObservationDiagnostic>,
        ),
        RecommendationQueryError,
    > {
        self.list_recommendations_with_workspace()
            .map(|(_, recommendations, diagnostics)| (recommendations, diagnostics))
    }

    pub(crate) fn list_recommendations_with_workspace(
        &self,
    ) -> Result<
        (
            String,
            Vec<crate::taskmaster::Recommendation>,
            Vec<crate::workflow_observations::ObservationDiagnostic>,
        ),
        RecommendationQueryError,
    > {
        crate::taskmaster::assessment_access::with_recommendations(
            &self.state,
            false,
            RecommendationQueryError::Store,
            |workspace, recommendations| {
                Ok((
                    workspace.path.display().to_string(),
                    recommendations,
                    workspace.workflow_observations.diagnostics(),
                ))
            },
        )?
        .ok_or(RecommendationQueryError::Conflict)
    }

    pub(crate) fn get_recommendation(
        &self,
        id: &str,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationQueryError> {
        crate::taskmaster::assessment_access::with_recommendations(
            &self.state,
            false,
            RecommendationQueryError::Store,
            |_workspace, recommendations| {
                Ok(recommendations
                    .into_iter()
                    .find(|recommendation| recommendation.id == id))
            },
        )?
        .ok_or(RecommendationQueryError::Conflict)
    }

    pub(crate) fn dismiss_recommendation(
        &self,
        id: &str,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationDismissError> {
        crate::taskmaster::assessment_access::with_recommendations(
            &self.state,
            true,
            RecommendationDismissError::Store,
            |workspace, recommendations| {
                if recommendation_delivery_in_flight(&workspace.path, id) {
                    return Err(RecommendationDismissError::Conflict);
                }
                let Some(existing) = recommendations
                    .into_iter()
                    .find(|recommendation| recommendation.id == id)
                else {
                    return Ok(None);
                };
                self.require_advice_view(&existing)
                    .map_err(RecommendationDismissError::Store)?;
                if !matches!(
                    existing.recommendation_type,
                    RecommendationType::ImproveWorkflow | RecommendationType::Cleanup
                ) || !matches!(
                    existing.status,
                    RecommendationStatus::Proposed | RecommendationStatus::Executing
                ) {
                    return Err(RecommendationDismissError::Conflict);
                }
                workspace
                    .recommendation_store
                    .dismiss(id, chrono::Utc::now().to_rfc3339(), None)
                    .map_err(RecommendationDismissError::Store)
            },
        )?
        .ok_or(RecommendationDismissError::Conflict)
    }

    /// Attaches or supersedes one evidence packet on an existing workflow
    /// recommendation. The caller must be the packet's source session; this
    /// remains a projection update and never creates or starts a session.
    pub(crate) fn report_completion_packet(
        &self,
        id: &str,
        source_session_id: &str,
        packet: crate::taskmaster::completion::CompletionPacket,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationPacketError> {
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard
            .as_ref()
            .ok_or(RecommendationPacketError::Conflict)?;
        let Some(existing) = workspace
            .recommendation_store
            .get(id)
            .map_err(RecommendationPacketError::Store)?
        else {
            return Ok(None);
        };
        self.require_advice_view(&existing)
            .map_err(RecommendationPacketError::Store)?;
        crate::taskmaster::assessment_access::ensure_mutable(&existing)
            .map_err(RecommendationPacketError::Store)?;
        if existing.recommendation_type != RecommendationType::ImproveWorkflow
            || crate::taskmaster::is_inert_improvement(&existing)
            || existing.source_session_ids.len() != 1
            || existing.source_session_ids[0] != source_session_id
            || packet.source_session_id != source_session_id
            || packet.provenance.source_session_id != source_session_id
        {
            return Err(RecommendationPacketError::Conflict);
        }

        if let Some(current_packet) = existing.completion_packet.as_ref() {
            let replaced = workspace
                .recommendation_store
                .replace_completion_packet(
                    id,
                    current_packet.revision,
                    packet,
                    chrono::Utc::now().to_rfc3339(),
                )
                .map_err(RecommendationPacketError::Store)?;
            #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
            if let Some(item) = &replaced {
                workspace.recommendation_store.trial.report(item);
            }
            return Ok(replaced);
        }
        if existing.status != RecommendationStatus::Proposed
            || packet.revision != 1
            || packet.supersedes_packet_id.is_some()
            || !packet.lineage.is_empty()
        {
            return Err(RecommendationPacketError::Conflict);
        }
        let mut updated = existing;
        updated.completion_packet = Some(packet);
        updated.updated_at = chrono::Utc::now().to_rfc3339();
        workspace
            .recommendation_store
            .put(&updated)
            .map_err(RecommendationPacketError::Store)?;
        #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
        workspace.recommendation_store.trial.report(&updated);
        Ok(Some(updated))
    }

    /// Sends a Taskmaster-generated fix prompt into `session_id`'s live PTY
    /// through the same `submit_approved_input` path `request_plan_review`
    /// already uses — no session is created, resumed, or reconfigured; the
    /// prompt is delivered exactly as a keystroke followed by Enter would be.
    ///
    /// The recommendation is reserved (`Proposed` → `Executing`) *before*
    /// the PTY write, synchronously within the same lock acquisition as the
    /// eligibility checks. Without this, two concurrent accept requests for
    /// the same recommendation could both observe `Proposed`, both write to
    /// the terminal, and only one would win the later store transition —
    /// this reservation makes the second request lose at the eligibility
    /// check instead, before any write happens.
    pub(crate) async fn accept_recommendation_with_packet(
        &self,
        id: &str,
        session_id: &str,
        prompt_override: Option<String>,
        packet_mutation: Option<CompletionMutationRequest>,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationAcceptError> {
        let saved = SavedRecord::hold(&self.state, session_id).await;
        let saved = saved.map_err(|failure| match failure {
            ReadFailure::Missing => RecommendationAcceptError::SessionNotFound,
            failure => RecommendationAcceptError::Store(storage_failed(failure)),
        })?;
        let prepared = crate::taskmaster::assessment_access::with_recommendations(
            &self.state,
            true,
            RecommendationAcceptError::Store,
            |workspace, recommendations| {
                let Some(recommendation) = recommendations
                    .into_iter()
                    .find(|recommendation| recommendation.id == id)
                else {
                    return Ok(None);
                };
                self.require_advice_view(&recommendation)
                    .map_err(RecommendationAcceptError::Store)?;
                if recommendation.recommendation_type != RecommendationType::ImproveWorkflow
                    || recommendation.status != RecommendationStatus::Proposed
                {
                    return Err(RecommendationAcceptError::Conflict);
                }
                let metadata = record_in(workspace, saved.as_ref(), session_id)
                    .ok_or(RecommendationAcceptError::SessionNotFound)?;
                if metadata.lifecycle != "alive" {
                    return Err(RecommendationAcceptError::Conflict);
                }
                let (runtime_identity, control_tx) = {
                    let sessions = self.state.sessions.lock().unwrap();
                    let handle = sessions
                        .get(session_id)
                        .ok_or(RecommendationAcceptError::Conflict)?;
                    (handle.runtime.identity(), handle.runtime.control_tx.clone())
                };
                let target = RecommendationDeliveryTarget {
                    #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
                    trial: workspace.recommendation_store.trial.ticket(),
                    session_id: session_id.to_string(),
                    runtime_identity,
                    control_tx,
                    workspace: RecommendationDeliveryWorkspace::capture(workspace),
                };
                let fixed = crate::taskmaster::fixed_improvement_handoff(
                    &recommendation,
                    prompt_override.is_some(),
                    packet_mutation.is_some(),
                )
                .map_err(|_| RecommendationAcceptError::Conflict)?;
                let begin_execution = || {
                    workspace
                        .recommendation_store
                        .begin_execution(
                            id,
                            session_id.to_string(),
                            chrono::Utc::now().to_rfc3339(),
                        )
                        .map_err(RecommendationAcceptError::Store)?
                        .ok_or(RecommendationAcceptError::Conflict)
                };
                let prompt = match (fixed, recommendation.completion_packet.as_ref()) {
                    (Some(prompt), _) => {
                        begin_execution()?;
                        prompt
                    }
                    (None, _)
                        if crate::taskmaster::is_improvement_investigation(&recommendation) =>
                    {
                        if recommendation.completion_packet.is_some() || packet_mutation.is_some() {
                            return Err(RecommendationAcceptError::Conflict);
                        }
                        let prompt = crate::taskmaster::build_fix_prompt(&recommendation);
                        begin_execution()?;
                        prompt
                    }
                    (None, Some(packet)) => {
                        if prompt_override.is_some() {
                            return Err(RecommendationAcceptError::Conflict);
                        }
                        let mutation = packet_mutation
                            .as_ref()
                            .ok_or(RecommendationAcceptError::Conflict)?;
                        workspace
                            .recommendation_store
                            .begin_execution_checked(
                                id,
                                session_id.to_string(),
                                chrono::Utc::now().to_rfc3339(),
                                mutation,
                                "user".into(),
                            )
                            .map_err(RecommendationAcceptError::Store)?
                            .ok_or(RecommendationAcceptError::Conflict)?;
                        format!("{}\r", packet.action.prompt.trim_end_matches('\r'))
                    }
                    (None, None) => {
                        let prompt = prompt_override
                            .map(|prompt| {
                                ensure_recommendation_handoff_contract(prompt, &recommendation)
                            })
                            .unwrap_or_else(|| {
                                crate::taskmaster::build_fix_prompt(&recommendation)
                            });
                        begin_execution()?;
                        prompt
                    }
                };
                let delivery_guard =
                    RecommendationDeliveryGuard::new(&workspace.path, &recommendation.id);
                Ok(Some((
                    prompt,
                    recommendation.title.clone(),
                    delivery_guard,
                    target,
                )))
            },
        )?
        .ok_or(RecommendationAcceptError::Conflict)?;
        // The delivery and the session's other writes need its lane.
        drop(saved);
        let Some((prompt, title, delivery_guard, target)) = prepared else {
            return Ok(None);
        };

        // HTTP cancellation only stops waiting for the result; it must not
        // drop the reservation while the writer can still deliver the input.
        let application = Self::new(self.state.clone());
        let id = id.to_string();
        tokio::spawn(async move {
            application
                .deliver_recommendation_input(id, prompt, title, delivery_guard, target)
                .await
        })
        .await
        .map_err(|_| RecommendationAcceptError::Conflict)?
    }

    async fn deliver_recommendation_input(
        self,
        id: String,
        prompt: String,
        title: String,
        delivery_guard: RecommendationDeliveryGuard,
        target: RecommendationDeliveryTarget,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationAcceptError> {
        let _delivery_guard = delivery_guard;
        let admission_state = self.state.clone();
        let admission_workspace = target.workspace.clone();
        let admission_id = id.clone();
        let delivery =
            crate::runtime::terminal_runtime::submit_approved_input_to_runtime_with_admission(
                &self.state,
                &target.session_id,
                &target.runtime_identity,
                &target.control_tx,
                prompt,
                move |send| {
                    crate::taskmaster::assessment_access::with_recommendations(
                        &admission_state,
                        false,
                        |_| (),
                        |workspace, recommendations| {
                            if !admission_workspace.matches(workspace)
                                || !recommendations.iter().any(|recommendation| {
                                    recommendation.id == admission_id
                                        && recommendation.status == RecommendationStatus::Executing
                                })
                            {
                                return Err(());
                            }
                            send()
                        },
                    )?
                    .ok_or(())
                },
            )
            .await;

        // A replaced workspace owns another store. Leave the old reservation
        // for recovery rather than finalizing it against a new instance.
        if delivery.is_err() {
            let _ = self
                .settle_recommendation_delivery(&id, &title, &target, false)
                .await;
            let _ = crate::taskmaster::assessment_access::with_recommendations(
                &self.state,
                true,
                RecommendationAcceptError::Store,
                |_workspace, _recommendations| Ok(()),
            );
            return Err(RecommendationAcceptError::Conflict);
        }

        self.settle_recommendation_delivery(&id, &title, &target, true)
            .await
    }

    /// Completes an ordinary proposal after the reporting session independently
    /// verified the work. This path intentionally never admits terminal input.
    pub(crate) fn complete_indirect_recommendation(
        &self,
        id: &str,
        session_id: &str,
        token: &str,
        summary: Option<String>,
    ) -> Result<Option<Recommendation>, RecommendationCompleteError> {
        let saved = self.reporting_session(session_id)?;
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard
            .as_ref()
            .ok_or(RecommendationCompleteError::Conflict)?;
        if !record_in(workspace, saved.as_ref(), session_id).is_some_and(|metadata| {
            metadata.lifecycle == "alive" && metadata.lifecycle_phase == "active"
        }) || !self
            .state
            .sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|handle| {
                handle.info.lifecycle == "alive" && handle.info.lifecycle_phase == "active"
            })
            || !crate::runtime::terminal_runtime::verify_workflow_report_token(session_id, token)
        {
            return Err(RecommendationCompleteError::Conflict);
        }
        let Some(existing) = workspace
            .recommendation_store
            .get(id)
            .map_err(RecommendationCompleteError::Store)?
        else {
            return Ok(None);
        };
        self.require_advice_view(&existing)
            .map_err(RecommendationCompleteError::Store)?;
        let completed = workspace
            .recommendation_store
            .complete_indirect(id, session_id, chrono::Utc::now().to_rfc3339())
            .map_err(RecommendationCompleteError::Store)?
            .ok_or(RecommendationCompleteError::Conflict)?;
        if existing.status != RecommendationStatus::Completed {
            Self::record_recommendation_completion(workspace, &existing, session_id, summary)?;
        }
        Ok(Some(completed))
    }

    /// Completes an accepted Taskmaster recommendation from the reporting
    /// capability owned by the session that received its fix prompt.
    pub(crate) fn complete_recommendation_with_packet(
        &self,
        id: &str,
        session_id: &str,
        summary: Option<String>,
        packet_mutation: Option<CompletionMutationRequest>,
    ) -> Result<Option<crate::taskmaster::Recommendation>, RecommendationCompleteError> {
        let saved = self.reporting_session(session_id)?;
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard
            .as_ref()
            .ok_or(RecommendationCompleteError::Conflict)?;
        if saved.is_some() && record_in(workspace, saved.as_ref(), session_id).is_none() {
            return Err(RecommendationCompleteError::Conflict);
        }
        let Some(existing) = workspace
            .recommendation_store
            .get(id)
            .map_err(RecommendationCompleteError::Store)?
        else {
            return Ok(None);
        };

        self.require_advice_view(&existing)
            .map_err(RecommendationCompleteError::Store)?;
        if crate::taskmaster::is_unverified_improvement(&existing) && packet_mutation.is_some() {
            return Err(RecommendationCompleteError::Conflict);
        }
        if existing.recommendation_type != RecommendationType::ImproveWorkflow
            || existing.target_session_id.as_deref() != Some(session_id)
        {
            return Err(RecommendationCompleteError::Conflict);
        }

        let completed = match (&existing.completion_packet, &existing.status) {
            (Some(_), _) => {
                let mutation = packet_mutation
                    .as_ref()
                    .ok_or(RecommendationCompleteError::Conflict)?;
                let completed = workspace
                    .recommendation_store
                    .complete_accepted_checked(id, chrono::Utc::now().to_rfc3339(), mutation)
                    .map_err(RecommendationCompleteError::Store)?
                    .ok_or(RecommendationCompleteError::Conflict)?;
                // A completed packet retry still needs the same revision,
                // evidence fingerprint, and idempotency key checked above.
                if existing.status == RecommendationStatus::Completed {
                    return Ok(Some(completed));
                }
                completed
            }
            // Completed legacy retries never append another history event.
            (None, RecommendationStatus::Completed) => return Ok(Some(existing)),
            (None, RecommendationStatus::Accepted) => workspace
                .recommendation_store
                .complete_accepted(id, chrono::Utc::now().to_rfc3339())
                .map_err(RecommendationCompleteError::Store)?
                .ok_or(RecommendationCompleteError::Conflict)?,
            (None, _) => return Err(RecommendationCompleteError::Conflict),
        };
        Self::record_recommendation_completion(workspace, &existing, session_id, summary)?;
        #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
        workspace.recommendation_store.trial.complete(&existing);
        Ok(Some(completed))
    }

    fn record_recommendation_completion(
        workspace: &WorkspaceState,
        existing: &Recommendation,
        session_id: &str,
        summary: Option<String>,
    ) -> Result<(), RecommendationCompleteError> {
        let id = &existing.id;
        let event = metadata::Event {
            event_type: "taskmaster_fix_completed".into(),
            timestamp: iso_now(),
            status: "working".into(),
            observed_status: Some("working".into()),
            confidence: None,
            summary: Some(completion_summary(existing, summary)),
            source: Some("agent".into()),
            recommendation_id: Some(id.to_string()),
        };
        if let Err(error) = workspace.metadata.try_append_event(session_id, &event) {
            if let Err(rollback_error) = workspace.recommendation_store.put(existing) {
                tracing::error!(
                    recommendation_id = %id,
                    %error,
                    %rollback_error,
                    "failed to roll back recommendation after completion event persistence failure"
                );
            }
            return Err(RecommendationCompleteError::Store(
                crate::taskmaster::store::StoreError::Io(error),
            ));
        }
        Ok(())
    }

    /// Persists one Peon observation under one workspace snapshot.
    ///
    /// The workspace lock covers both the priority read and metadata merge so
    /// a workspace switch cannot separate the decision from the write. The
    /// caller retains ownership of active-hook normalization, live projection,
    /// and retry scheduling.
    #[cfg(test)]
    pub(crate) fn persist_peon_observation_for_test(
        &self,
        session_id: &str,
        inference: Option<&peon::PeonInference>,
        provider_observation: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        timestamp: &str,
    ) -> PeonInferencePersistenceResult {
        self.persist_peon_observation_inner(
            session_id,
            inference,
            provider_observation,
            history_summary,
            timestamp,
            None,
        )
        .expect("the test observation has no attempt to supersede")
    }

    /// Returns None when the output attempt or capture has been superseded.
    pub(crate) fn persist_peon_observation(
        &self,
        context: &AttemptContextView,
        capture: &PeonOutputCaptureIdentity,
        inference: Option<&peon::PeonInference>,
        provider_observation: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        timestamp: &str,
    ) -> Option<PeonInferencePersistenceResult> {
        self.persist_peon_observation_inner(
            context.session_id(),
            inference,
            provider_observation,
            history_summary,
            timestamp,
            Some((context, capture)),
        )
    }

    fn persist_peon_observation_inner(
        &self,
        session_id: &str,
        inference: Option<&peon::PeonInference>,
        provider_observation: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        timestamp: &str,
        output_attempt: Option<(&AttemptContextView, &PeonOutputCaptureIdentity)>,
    ) -> Option<PeonInferencePersistenceResult> {
        let result = match self.sql_writes() {
            Some(writes) => self.persist_peon_observation_sql(
                &writes,
                inference,
                provider_observation,
                history_summary,
                timestamp,
                output_attempt,
            )?,
            None => self.persist_peon_observation_inner_locked(
                session_id,
                inference,
                provider_observation,
                history_summary,
                timestamp,
                output_attempt,
            )?,
        };
        let authority = crate::runtime::prompt_authority::registry();
        let clear_pending = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_some_and(|handle| handle.runtime.prompt_tuple_clear_pending);
        if authority.reset_commit_pending(session_id) && !clear_pending {
            self.commit_prompt_identity_reset(session_id);
        }
        Some(result)
    }

    fn persist_peon_observation_sql(
        &self,
        writes: &Arc<sql_writes::SessionWrites>,
        inference: Option<&peon::PeonInference>,
        provider: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        timestamp: &str,
        output_attempt: Option<(&AttemptContextView, &PeonOutputCaptureIdentity)>,
    ) -> Option<PeonInferencePersistenceResult> {
        use sql_runtime::PeonSaved;
        // Every production result belongs to a captured attempt.
        let (context, capture) = output_attempt?;
        let current = {
            let sessions = self.state.sessions.lock().unwrap();
            sessions.get(context.session_id()).is_some_and(|handle| {
                context.is_current_with_session(handle) && capture.is_current_for(&handle.runtime)
            })
        };
        if !current {
            return None;
        }
        if let Some(provider) = provider {
            sql_descriptive::persist_provider_context(writes, context, capture, provider);
        }
        let workspace_path = {
            let workspace = self.state.workspace.lock().unwrap();
            workspace.as_ref().map(|workspace| workspace.path.clone())
        };
        let saved = inference.map(|inference| {
            let findings = sql_runtime::PeonFindings {
                context: context.clone(),
                capture: capture.clone(),
                inference: inference.clone(),
                provider: provider.cloned(),
                history_summary: history_summary.map(str::to_owned),
                timestamp: timestamp.to_owned(),
            };
            self.persist_peon_findings_sql(writes, findings)
        });
        if matches!(saved, Some(PeonSaved::Superseded)) {
            return None;
        }
        Some(PeonInferencePersistenceResult {
            inference_persisted: matches!(saved, Some(PeonSaved::Saved)),
            permanent_hold: matches!(saved, Some(PeonSaved::Held { permanent: true })),
            // The live title already follows every saved one.
            label_update: None,
            workspace_path,
        })
    }

    fn persist_peon_observation_inner_locked(
        &self,
        session_id: &str,
        inference: Option<&peon::PeonInference>,
        provider_observation: Option<&crate::providers::ProviderObservation>,
        history_summary: Option<&str>,
        timestamp: &str,
        output_attempt: Option<(&AttemptContextView, &PeonOutputCaptureIdentity)>,
    ) -> Option<PeonInferencePersistenceResult> {
        let label_epochs = self.state.peon.label_epochs.read().unwrap();
        let captured_label_epoch = label_epochs.get(session_id).copied().unwrap_or(0);
        let workspace_guard = self.state.workspace.lock().unwrap();
        // The workspace lock is acquired before the sessions lock to match
        // the rest of the application layer. Validate the attempt and capture
        // while holding both locks so neither runtime replacement nor accepted
        // input can move the boundary before the durable inference write.
        let mut sessions_guard = self.state.sessions.lock().unwrap();
        if output_attempt.is_some_and(|(context, capture)| {
            !sessions_guard.get(session_id).is_some_and(|handle| {
                context.is_current_with_session(handle) && capture.is_current_for(&handle.runtime)
            })
        }) {
            return None;
        }

        let Some(workspace) = workspace_guard.as_ref() else {
            return Some(PeonInferencePersistenceResult {
                inference_persisted: false,
                permanent_hold: false,
                label_update: None,
                workspace_path: None,
            });
        };
        let workspace_path = Some(workspace.path.clone());
        if let Some(handle) = sessions_guard
            .get_mut(session_id)
            .filter(|handle| handle.runtime.prompt_tuple_clear_pending)
        {
            let user_owned = workspace
                .metadata
                .read_session(session_id)
                .is_some_and(|metadata| metadata.attention_source() == "user");
            if !user_owned
                && !matches!(
                    workspace.metadata.clear_prompt_authority_tuple(session_id),
                    metadata::AttentionMergeResult::Accepted
                        | metadata::AttentionMergeResult::Ignored
                )
            {
                return Some(PeonInferencePersistenceResult {
                    inference_persisted: false,
                    permanent_hold: false,
                    label_update: None,
                    workspace_path,
                });
            }
            handle.runtime.prompt_tuple_clear_pending = false;
        }

        let live_handle = sessions_guard.get(session_id);
        let live_harness_id = live_handle.and_then(|handle| {
            handle
                .info
                .harness_id
                .as_deref()
                .or(handle.info.harness.as_deref())
        });
        let attention_policy = match live_handle {
            Some(handle) => sql_runtime::peon_policy(session_id, handle),
            None => match workspace.metadata.read_session(session_id) {
                Some(meta) if meta.harness == "antigravity" => PeonPolicy::PreserveAttention,
                Some(meta) if matches!(meta.harness.as_str(), "codex" | "opencode") => {
                    PeonPolicy::NonPrompt
                }
                _ => PeonPolicy::Infer,
            },
        };

        if let Some(observation) = provider_observation {
            workspace
                .metadata
                .persist_provider_context(session_id, observation);
        }

        let Some(inference) = inference else {
            return Some(PeonInferencePersistenceResult {
                inference_persisted: false,
                permanent_hold: false,
                label_update: None,
                workspace_path,
            });
        };

        // The merge enforces the source-priority ladder itself (issue #400);
        // its outcome is the only gate.
        let prompt_harness = matches!(live_harness_id, Some("claude-code" | "copilot"));
        let guarded_inference = (prompt_harness
            && crate::runtime::prompt_authority::registry().identity_reset_pending(session_id)
            && inference.harness_session_id.is_some())
        .then(|| {
            let mut inference = inference.clone();
            inference.harness_session_id = None;
            inference
        });
        let inference = guarded_inference.as_ref().unwrap_or(inference);
        let merge_result = workspace
            .metadata
            .merge_peon_inference_with_history_policy_scoped(
                session_id,
                inference,
                timestamp,
                provider_observation,
                history_summary,
                attention_policy.borrowed(),
            );

        Some(match merge_result {
            Ok((metadata::PeonMergeOutcome::Applied, attention_written)) => {
                if let (Some(handle), Some(stored)) = (
                    sessions_guard.get_mut(session_id),
                    workspace.metadata.read_session(session_id),
                ) {
                    crate::runtime::observed_status::mirror_committed_attention(
                        handle,
                        &stored,
                        crate::runtime::observed_status::AttentionMirrorOptions::peon(
                            attention_written,
                        ),
                    );
                }
                PeonInferencePersistenceResult {
                    inference_persisted: true,
                    permanent_hold: false,
                    label_update: workspace
                        .metadata
                        .read_session(session_id)
                        .map(|meta| (meta.label, captured_label_epoch)),
                    workspace_path,
                }
            }
            Ok((metadata::PeonMergeOutcome::SkippedHigherPriority { permanent_hold }, _)) => {
                tracing::debug!(session_id, "peon: skipping, higher-priority source exists");
                PeonInferencePersistenceResult {
                    inference_persisted: false,
                    permanent_hold,
                    label_update: None,
                    workspace_path,
                }
            }
            Err(error) => {
                tracing::warn!(session_id, %error, "peon: inference not persisted");
                PeonInferencePersistenceResult {
                    inference_persisted: false,
                    permanent_hold: false,
                    label_update: None,
                    workspace_path,
                }
            }
        })
    }

    /// Persists the final Peon scan under one workspace snapshot.
    ///
    /// The ended-session lifecycle check happens before provider context or
    /// workflow evidence is written. Provider context is attempted whenever a
    /// workspace and scan result exist; workflow evidence additionally
    /// requires session metadata. The caller retains final-snapshot
    /// selection, timeout handling, evaluator scheduling, and completion.
    pub(crate) fn persist_final_peon_scan(
        &self,
        session_id: &str,
        generation: u64,
        scan_result: Option<&crate::providers::ProviderRunResult>,
        captured_output: &[String],
    ) -> FinalPeonScanResult {
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return FinalPeonScanResult {
                should_finalize: true,
                observation_accepted: false,
                metadata: None,
            };
        };

        let metadata = workspace.metadata.read_session(session_id);
        if metadata
            .as_ref()
            .is_some_and(|session| session.lifecycle_phase == "ended")
        {
            return FinalPeonScanResult {
                should_finalize: false,
                observation_accepted: false,
                metadata,
            };
        }
        let Some(scan_result) = scan_result else {
            return FinalPeonScanResult {
                should_finalize: true,
                observation_accepted: false,
                metadata,
            };
        };

        if let Some(observation) = scan_result.observation.as_ref() {
            workspace
                .metadata
                .persist_provider_context(session_id, observation);
        }

        let Some(metadata) = metadata else {
            return FinalPeonScanResult {
                should_finalize: true,
                observation_accepted: false,
                metadata: None,
            };
        };

        if scan_result.inference.is_none() {
            tracing::warn!(
                session_id = %session_id,
                timeout_secs = self.state.peon.config.final_scan_timeout_secs,
                "final peon scan returned no inference; finalizing with fallback snapshot"
            );
        }

        let mut observation_accepted = false;
        for (index, candidate) in scan_result
            .inference
            .iter()
            .flat_map(|inference| &inference.workflow_observations)
            .enumerate()
        {
            if !peon::evidence_is_grounded(&candidate.evidence, captured_output) {
                tracing::warn!(
                    session_id = %session_id,
                    candidate_index = index,
                    "dropping final peon workflow observation: evidence not grounded in captured terminal output"
                );
                continue;
            }
            let key = format!("final-scan:{generation}:{index}");
            let mut recorded = false;
            for attempt in 0..3 {
                let result = workspace.workflow_observations.record_observation(
                    session_id,
                    crate::workflow_observations::ObservationOrigin::Peon,
                    &key,
                    crate::workflow_observations::ObservationCandidate {
                        kind: candidate.kind,
                        description: candidate.description.clone(),
                        evidence: candidate.evidence.clone(),
                        problem_area: candidate.problem_area.clone(),
                        reported_impact: candidate.reported_impact,
                        confidence: Some(candidate.confidence),
                    },
                );
                match result {
                    Ok(crate::workflow_observations::RecordOutcome::Accepted(_)) => {
                        observation_accepted = true;
                        recorded = true;
                        break;
                    }
                    Ok(crate::workflow_observations::RecordOutcome::Duplicate { .. }) => {
                        // A retry of the live Peon path may have already
                        // made this final-scan evidence durable.
                        recorded = true;
                        break;
                    }
                    Err(error) if attempt < 2 && is_retryable_observation_record_error(&error) => {}
                    Err(error) => {
                        tracing::warn!(
                            session_id = %session_id,
                            candidate_index = index,
                            %error,
                            "final peon workflow observation could not be recorded"
                        );
                        break;
                    }
                }
            }
            if !recorded {
                tracing::warn!(
                    session_id = %session_id,
                    candidate_index = index,
                    "final peon workflow observation remained unrecorded after retries"
                );
            }
        }

        FinalPeonScanResult {
            should_finalize: true,
            observation_accepted,
            metadata: Some(metadata),
        }
    }

    /// Records Peon workflow observations for one captured output range.
    ///
    /// Workspace attribution, stable idempotency keys, persistence, and retry
    /// classification live here. The caller retains ownership of capture
    /// cursors, retry timers, and evaluator scheduling.
    #[cfg(test)]
    pub(crate) fn record_peon_workflow_observations_for_test(
        &self,
        session_id: &str,
        captured_workspace_path: Option<&Path>,
        output_range: &PeonObservationOutputRange,
        captured_output: &[String],
        candidates: &[peon::PeonWorkflowObservation],
    ) -> PeonObservationRecordResult {
        self.record_peon_workflow_observations_inner(
            session_id,
            captured_workspace_path,
            output_range,
            captured_output,
            candidates,
            None,
        )
    }

    pub(crate) fn record_peon_workflow_observations(
        &self,
        captured_workspace_path: Option<&Path>,
        context: &crate::runtime::peon_runtime::AttemptContextView,
        output_range: &PeonObservationOutputRange,
        captured_output: &[String],
        candidates: &[peon::PeonWorkflowObservation],
    ) -> PeonObservationRecordResult {
        self.record_peon_workflow_observations_inner(
            context.session_id(),
            captured_workspace_path,
            output_range,
            captured_output,
            candidates,
            Some(context),
        )
    }

    fn record_peon_workflow_observations_inner(
        &self,
        session_id: &str,
        captured_workspace_path: Option<&Path>,
        output_range: &PeonObservationOutputRange,
        captured_output: &[String],
        candidates: &[peon::PeonWorkflowObservation],
        attempt: Option<&crate::runtime::peon_runtime::AttemptContextView>,
    ) -> PeonObservationRecordResult {
        if let Some(writes) = self.sql_writes() {
            return self.record_peon_evidence_sql(
                &writes,
                captured_workspace_path,
                session_id,
                output_range,
                grounded_candidates(session_id, captured_output, candidates),
                |handle| attempt.is_none_or(|attempt| attempt.is_current_with_session(handle)),
            );
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return PeonObservationRecordResult {
                accepted_observation: false,
                output_range_completed: true,
            };
        };
        if !workspace_path_matches(&workspace.path, captured_workspace_path) {
            return PeonObservationRecordResult {
                accepted_observation: false,
                output_range_completed: true,
            };
        }

        let _sessions_guard = if let Some(context) = attempt {
            let sessions = self.state.sessions.lock().unwrap();
            let current = sessions
                .get(session_id)
                .is_some_and(|handle| context.is_current_with_session(handle));
            let attempt = context.attempt();
            let range_matches_attempt = output_range.runtime_instance_id
                == attempt.runtime_identity.runtime_instance_id
                && output_range.run_generation == attempt.runtime_identity.run_generation;
            if !current || !range_matches_attempt {
                return PeonObservationRecordResult {
                    accepted_observation: false,
                    output_range_completed: true,
                };
            }
            Some(sessions)
        } else {
            None
        };
        match workspace.metadata.session_reader().try_read(session_id) {
            Ok(Some(_)) => {}
            // A deleted session's output is done; a refused read keeps it.
            missing => {
                return PeonObservationRecordResult {
                    accepted_observation: false,
                    output_range_completed: missing.is_ok(),
                };
            }
        }

        let mut accepted_observation = false;
        let mut output_range_completed = true;
        for (candidate_index, candidate) in
            grounded_candidates(session_id, captured_output, candidates)
        {
            let key = output_range.key(session_id, candidate_index);
            let result = workspace.workflow_observations.record_observation(
                session_id,
                crate::workflow_observations::ObservationOrigin::Peon,
                &key,
                candidate,
            );
            if matches!(
                &result,
                Ok(crate::workflow_observations::RecordOutcome::Accepted(_))
            ) {
                accepted_observation = true;
            }
            if result
                .as_ref()
                .is_err_and(is_retryable_observation_record_error)
            {
                output_range_completed = false;
            }
        }

        PeonObservationRecordResult {
            accepted_observation,
            output_range_completed,
        }
    }

    /// Records one authenticated Agent workflow observation. The HTTP layer
    /// owns authentication and request validation; this operation owns the
    /// active-workspace/session checks and server-selected Agent origin while
    /// the workspace lock is held.
    pub(crate) fn record_agent_workflow_observation(
        &self,
        session_id: &str,
        idempotency_key: &str,
        candidate: crate::workflow_observations::ObservationCandidate,
    ) -> Result<crate::workflow_observations::RecordOutcome, WorkflowObservationPersistenceError>
    {
        if let Some(writes) = self.sql_writes() {
            return record_agent_evidence_sql(&writes, session_id, idempotency_key, candidate);
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return Err(WorkflowObservationPersistenceError::NoWorkspace);
        };
        if workspace.metadata.read_session(session_id).is_none() {
            return Err(WorkflowObservationPersistenceError::SessionNotInWorkspace);
        }
        workspace
            .workflow_observations
            .record_observation(
                session_id,
                crate::workflow_observations::ObservationOrigin::Agent,
                idempotency_key,
                candidate,
            )
            .map_err(WorkflowObservationPersistenceError::Record)
    }

    /// Records live capacity-state bookkeeping for accepted non-focus terminal
    /// input: always invalidates any in-flight capacity projection fence, and
    /// arms the usage-limit recheck only when the input submitted a line.
    pub(crate) fn record_terminal_input_capacity(&self, id: &str, submitted_line: bool) {
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions.get_mut(id) else {
            return;
        };
        handle
            .capacity
            .note_terminal_input(handle.output_buffer.revision(), submitted_line);
    }

    /// Arms the first capacity recheck after a usage-limit-latched session
    /// receives a submitted line. This is live runtime bookkeeping only.
    #[cfg(test)]
    pub(crate) fn arm_usage_limit_recheck(&self, id: &str) {
        self.record_terminal_input_capacity(id, true);
    }

    /// Records accepted, non-sensitive user input and seeds the session topic
    /// when the persisted label is still the placeholder, or replaces a label
    /// that was seeded only from the session's bootstrap prompt. The latter is
    /// the one-time handoff from inherited startup context to the first real
    /// terminal instruction. The caller owns sensitivity/descriptive
    /// classification and any epoch guard that surrounds this mutation and
    /// subsequent refinement queueing.
    #[cfg(test)]
    pub(crate) fn record_user_input_topic(
        &self,
        id: &str,
        label_line: &str,
        label_worthy: bool,
        expected_summary: Option<&metadata::SummaryWritePosition>,
    ) -> bool {
        self.record_user_input_topic_with_sync(
            id,
            label_line,
            label_worthy,
            expected_summary,
            false,
        )
        .0
    }

    pub(crate) fn record_user_input_topic_with_sync(
        &self,
        id: &str,
        label_line: &str,
        label_worthy: bool,
        expected_summary: Option<&metadata::SummaryWritePosition>,
        allow_deferred_sync: bool,
    ) -> (
        bool,
        Option<metadata::session_transactions::PlainInputDirectorySync>,
    ) {
        #[cfg(not(unix))]
        let _ = allow_deferred_sync;
        let workspace_guard = self.state.workspace.lock().unwrap();
        // Retain the live ownership check through the durable write and mirror.
        #[cfg(unix)]
        let plain_candidate = allow_deferred_sync && expected_summary.is_none();
        let mut summary_sessions = expected_summary.map(|_| self.state.sessions.lock().unwrap());
        let expected_summary = expected_summary.filter(|_| {
            summary_sessions
                .as_ref()
                .and_then(|sessions| sessions.get(id))
                .is_some_and(crate::runtime::observed_status::can_clear_input_summary)
        });
        let Some(workspace) = workspace_guard.as_ref() else {
            return (false, None);
        };
        let should_seed_label = |metadata: &metadata::SessionMetadata| {
            label_worthy && metadata::attention_mutations::seeds_input_label(metadata)
        };
        #[cfg(unix)]
        if plain_candidate && workspace.adopted_identity.is_some() {
            if let Some(lease) = workspace.lease.as_deref() {
                match workspace.metadata.try_publish_plain_last_input(
                    id,
                    label_line,
                    lease,
                    |metadata| {
                        metadata.lifecycle == "alive"
                            && metadata.lifecycle_phase == "active"
                            && metadata.observed_status.as_deref() == Some("working")
                            && metadata.attention.as_deref() == Some("working")
                            && metadata.provenance.attention_source.as_deref() == Some("process")
                            && metadata.provenance.attention_confidence == Some(1.0)
                            && metadata.needs_user_input.is_none()
                            && metadata.detected_question.is_none()
                            && metadata.suggested_options.is_none()
                            && !should_seed_label(metadata)
                    },
                ) {
                    Ok(Some(sync)) => return (false, Some(sync)),
                    Ok(None) => {} // Ineligible before staging; use the ordinary transaction once.
                    Err(_) => return (false, None), // Never retry a started mutation.
                }
            }
        }
        let saved = workspace
            .metadata
            .apply_attention(id, || AttentionMutation::UserInputTopic {
                line: label_line.into(),
                label_worthy,
                summary: workspace.metadata.unreplaced_summary(id, expected_summary),
            });
        let Ok((
            Some(saved),
            AttentionEffect::Topic {
                seeded_label,
                summary_cleared,
            },
        )) = saved
        else {
            return (false, None);
        };
        if !seeded_label && !summary_cleared {
            return (false, None);
        }
        let Some(handle) = summary_sessions
            .get_or_insert_with(|| self.state.sessions.lock().unwrap())
            .get_mut(id)
        else {
            return (seeded_label, None);
        };
        if seeded_label {
            handle.info.label = saved.metadata.label.clone();
        }
        if summary_cleared {
            crate::runtime::observed_status::mirror_current_summary(
                &mut handle.info,
                &saved.metadata,
            );
        }
        (seeded_label, None)
    }

    pub(crate) async fn transition_session_status(
        &self,
        id: &str,
        expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
        status: &str,
    ) -> bool {
        let Some(status) = TransitionStatus::parse(status) else {
            return false;
        };
        let captured = if status.is_terminal() {
            crate::runtime::session_runtime::close_runtime_generation(
                &self.state,
                id,
                expected_generation,
            )
        } else {
            None
        };
        let expected_generation =
            expected_generation.or(captured.map(|identity| identity.run_generation));
        self.change_status(id, expected_generation, status, None)
            .await
            .unwrap_or_else(|error| {
                // A poisoned lock (from an unrelated panic elsewhere) is the only realistic
                // cause of a panic here — this crate treats poisoned locks as fatal
                // everywhere via `.lock().unwrap()`. Log with session context (more durable
                // than the bare panic hook in a daemon) and resume the unwind rather than
                // quietly returning `false`: a caller that sees `false` moves on assuming
                // the transition never happened, but the in-memory sessions-lock mutation
                // above may already have applied it, which would leave the session
                // permanently stuck in "ending" with finalization never scheduled.
                //
                // This deliberately differs from every other `spawn_blocking(...).await`
                // call site in this crate (`select_terminal_plan`, `report_session_plan_path`,
                // the harness/provider handlers), which convert a `JoinError` into a safe
                // fallback (a 500 status, `None`, `false`) instead of re-panicking. Those
                // sites can do that safely because a panic inside their closures happens
                // *before* any caller-visible mutation — there's nothing for the fallback to
                // contradict. Do not copy the graceful-fallback tail here without first
                // checking whether the same "already mutated in-memory before the panic
                // could happen" condition applies.
                tracing::error!(
                    error = %error,
                    session_id = %id,
                    "set_session_status: blocking task panicked"
                );
                std::panic::resume_unwind(error.into_panic())
            })
    }

    /// Persists the current runtime terminal size for dead-session replay.
    ///
    /// The sessions lock is released before the workspace lock is acquired.
    /// `authoritative` is used only by the terminal-status transition, which
    /// must write after the runtime enters `ending` or `ended`; live-resize
    /// writes back off during those phases.
    pub(crate) fn persist_terminal_size(&self, id: &str, authoritative: bool) {
        let _ = self.persist_terminal_size_with_snapshot(id, authoritative);
    }

    /// Persists the current PTY grid and returns the confirmed durable grid.
    ///
    /// The return value lets the runtime skip already-durable same-size writes.
    /// The authoritative finalizer uses the same write lock before publishing
    /// the ended metadata and event, so a historical replay cannot observe the
    /// terminal state before its final grid is available.
    pub(crate) fn persist_terminal_size_with_snapshot(
        &self,
        id: &str,
        authoritative: bool,
    ) -> Option<(u16, u16)> {
        let _write_guard = TERMINAL_SIZE_WRITE_LOCK.lock().unwrap();
        let snapshot = {
            let sessions = self.state.sessions.lock().unwrap();
            sessions.get(id).map(|handle| {
                (
                    matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended"),
                    handle.runtime.last_cols,
                    handle.runtime.last_rows,
                )
            })
        };
        let Some((is_terminal, cols, rows)) = snapshot else {
            return None;
        };
        if is_terminal && !authoritative {
            return None;
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let ws = workspace_guard.as_ref()?;
        ws.metadata.write_terminal_size(id, cols, rows);
        (ws.metadata.read_terminal_size(id) == Some((cols, rows))).then_some((cols, rows))
    }

    #[cfg(test)]
    pub(crate) fn bind_output_recency_store(
        &self,
        id: &str,
        generation: crate::runtime::session_runtime::RuntimeGeneration,
    ) {
        let workspace = self.state.workspace.lock().unwrap();
        let Some(ws) = workspace.as_ref() else {
            return;
        };
        let mut sessions = self.state.sessions.lock().unwrap();
        if let Some(handle) = sessions
            .get_mut(id)
            .filter(|h| h.runtime.run_generation() == generation)
        {
            handle
                .runtime
                .bind_output_recency_store(ws.metadata.session_reader());
        }
    }

    #[cfg(test)]
    fn capture_test_output_recency(&self, id: &str) -> Option<OutputRecencyTarget> {
        let generation = self.test_output_recency_generation(id);
        self.bind_output_recency_store(id, generation);
        self.state
            .sessions
            .lock()
            .unwrap()
            .get(id)?
            .runtime
            .output_recency_target(id)
    }

    pub(crate) fn persist_output_recency(&self, target: OutputRecencyTarget, timestamp: String) {
        use metadata::session_transactions::{SessionTransactionError, StagedOutputRecency};

        if let Some(writes) = self.sql_writes() {
            let current = {
                let workspace = self.state.workspace.lock().unwrap();
                let sessions = self.state.sessions.lock().unwrap();
                workspace
                    .as_ref()
                    .is_some_and(|ws| Arc::ptr_eq(&target.reader, &ws.metadata.session_reader()))
                    && sessions
                        .get(&target.id)
                        .is_some_and(|handle| handle.runtime.run_generation() == target.generation)
            };
            if current {
                Self::persist_output_recency_sql(&writes, &target.id, timestamp);
            }
            return;
        }
        let Ok(path) = target.reader.record_path(&target.id) else {
            return;
        };
        // One fresh attempt after a same-store record conflict. The candidate never
        // reserves the workspace or input fence while its bytes are being synced.
        for _ in 0..2 {
            let Ok(Some(staged)) = StagedOutputRecency::prepare(&path, &target.id, &timestamp)
            else {
                return;
            };
            let result = {
                let workspace = self.state.workspace.lock().unwrap();
                let Some(ws) = workspace
                    .as_ref()
                    .filter(|ws| Arc::ptr_eq(&target.reader, &ws.metadata.session_reader()))
                else {
                    return;
                };
                let sessions = self.state.sessions.lock().unwrap();
                if !sessions
                    .get(&target.id)
                    .is_some_and(|handle| handle.runtime.run_generation() == target.generation)
                {
                    return;
                }
                ws.metadata.publish_output_recency(&target.id, &staged)
            };
            match result {
                Ok(()) => {
                    let _ = staged.sync_after_publish();
                    return;
                }
                Err(SessionTransactionError::Conflict) => {}
                Err(SessionTransactionError::Io(_)) => return,
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn persist_test_output_recency(&self, id: &str, timestamp: String) {
        if let Some(target) = self.capture_test_output_recency(id) {
            self.persist_output_recency(target, timestamp);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_output_recency_generation(
        &self,
        id: &str,
    ) -> crate::runtime::session_runtime::RuntimeGeneration {
        let mut sessions = self.state.sessions.lock().unwrap();
        if let Some(handle) = sessions.get(id) {
            return handle.runtime.run_generation();
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let runtime = crate::runtime::session_runtime::SessionRuntime::detached_test();
        let generation = runtime.run_generation();
        sessions.insert(
            id.into(),
            SessionHandle {
                info: crate::test_support::test_session_info(id, id, ".", "running", "now"),
                runtime,
                kill_tx,
                active_work_hook: false,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
        generation
    }

    /// Appends one already-parsed terminal-output batch without holding the
    /// global workspace mutex across disk I/O. Per-session locking in
    /// `TerminalOutputHandle` still serializes appends, trims, reads, and
    /// event deletion for the same session ID.
    pub(crate) fn append_terminal_output_batch(
        &self,
        session_id: &str,
        records: &[metadata::TerminalOutputRecord],
    ) {
        let handle = {
            let workspace_guard = self.state.workspace.lock().unwrap();
            workspace_guard.as_ref().map(|workspace| {
                workspace
                    .metadata
                    .terminal_output_handle(session_id, workspace.lease.clone())
            })
        };
        if let Some(handle) = handle {
            handle.append_records(session_id, records);
        }
    }

    /// Trims persisted terminal output after runtime has drained all pending
    /// output batches and the persistence writer has completed.
    pub(crate) fn trim_terminal_output(&self, session_id: &str) {
        let handle = {
            let workspace_guard = self.state.workspace.lock().unwrap();
            workspace_guard.as_ref().map(|workspace| {
                workspace
                    .metadata
                    .terminal_output_handle(session_id, workspace.lease.clone())
            })
        };
        if let Some(handle) = handle {
            handle.trim(session_id, metadata::TERMINAL_OUTPUT_MAX_LINES);
        }
    }

    pub(crate) fn get_terminal_output(&self, session_id: &str) -> TerminalOutputQuery {
        let handle = {
            let workspace_guard = self.state.workspace.lock().unwrap();
            workspace_guard.as_ref().map(|workspace| {
                workspace
                    .metadata
                    .terminal_output_handle(session_id, workspace.lease.clone())
            })
        };
        let Some(handle) = handle else {
            return TerminalOutputQuery {
                lines: Vec::new(),
                size: None,
            };
        };
        let (lines, size) =
            handle.read_output_and_size(session_id, metadata::TERMINAL_OUTPUT_MAX_LINES);
        TerminalOutputQuery { lines, size }
    }

    /// Empty for an unknown session, but an error if the store could not say.
    pub(crate) fn get_summary_log(
        &self,
        session_id: &str,
    ) -> Result<Vec<SummaryLogQueryEntry>, ReadFailure> {
        let saved = match SavedRecord::read(&self.state, session_id) {
            Err(ReadFailure::Missing) => return Ok(Vec::new()),
            saved => saved?,
        };
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return Ok(Vec::new());
        };
        if record_in(workspace, saved.as_ref(), session_id).is_none() {
            return Ok(Vec::new());
        }
        let events = workspace.metadata.read_events(session_id);
        Ok(events
            .into_iter()
            .filter_map(|event| {
                let metadata::Event {
                    timestamp,
                    confidence,
                    summary: Some(summary),
                    source: Some(source),
                    recommendation_id,
                    ..
                } = event
                else {
                    return None;
                };
                Some(SummaryLogQueryEntry {
                    timestamp,
                    summary,
                    source,
                    confidence,
                    recommendation_id,
                })
            })
            .collect())
    }

    /// Returns one session's raw `WorkflowObservation` evidence records,
    /// ascending by `sequence`. Empty when there is no active workspace, the
    /// session is unknown, or the session has no recorded observations. A SQL
    /// workspace whose storage does not answer is an error.
    pub(crate) fn get_session_workflow_observations(
        &self,
        session_id: &str,
    ) -> Result<Vec<crate::workflow_observations::WorkflowObservation>, ReadFailure> {
        if let Some(writes) = self.sql_writes() {
            return match writes.read_evidence(session_id).map_err(ReadFailure::from) {
                Err(ReadFailure::Missing) => Ok(Vec::new()),
                read => read,
            };
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return Ok(Vec::new());
        };
        if workspace.metadata.read_session(session_id).is_none() {
            return Ok(Vec::new());
        }
        Ok(workspace
            .workflow_observations
            .session_observations(session_id)
            .unwrap_or_default())
    }

    /// Applies the Peon idle-timeout transition to persisted metadata and the
    /// live session. The persisted state is re-read while the workspace and
    /// sessions locks are held in that order; the live projection happens
    /// only after persistence succeeds. Idle selections from the Peon loop
    /// carry the selected run generation; lifecycle and authority are checked
    /// again at this boundary because they can change after selection.
    pub(crate) fn apply_idle_timeout(
        &self,
        id: &str,
        expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    ) {
        if let Some(writes) = self.sql_writes() {
            return self.apply_idle_timeout_sql(writes, id, expected_generation);
        }
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        if crate::runtime::prompt_authority::registry().is_active(id) {
            return;
        }
        let ws_guard = self.state.workspace.lock().unwrap();
        let Some(ws) = ws_guard.as_ref() else {
            return;
        };
        let mut sessions = self.state.sessions.lock().unwrap();
        let handle = sessions.get(id);
        if expected_generation.is_some_and(|generation| {
            !handle.is_some_and(|handle| handle.runtime.run_generation() == generation)
        }) || handle.is_some_and(|handle| !may_time_out(handle))
        {
            return;
        }
        let fields = crate::runtime::observed_status::process_transition_fields(
            crate::runtime::observed_status::ProcessTransition::IdleTimeout,
        );
        let result = ws
            .metadata
            .apply_attention(id, || AttentionMutation::IdleTimeout);
        if !matches!(result, Ok((Some(_), _))) {
            return;
        }
        if let Some(handle) = sessions.get_mut(id) {
            crate::runtime::observed_status::apply_process_transition_to_handle(
                &mut handle.info,
                &mut handle.runtime.attention_owner,
                &fields,
            );
        }
    }

    /// Resets a session's conversation topic after the runtime has confirmed
    /// a harness-declared reset command. The label epoch write guard spans the
    /// epoch bump, queued-work clearing, and both label projections so an
    /// older refinement cannot restore the previous conversation's label.
    pub(crate) fn reset_session_topic(
        &self,
        id: &str,
        expected_summary: Option<&metadata::SummaryWritePosition>,
    ) -> bool {
        let mut placeholder = crate::session_types::placeholder_label(id);
        let harness_identity = self.harness_identity(id);
        // Codex's identity grant is prepared before PTY delivery. Other
        // harnesses retain the existing post-delivery label-refresh block.
        if let Some((_, native_session_id)) =
            harness_identity.filter(|(harness, _)| harness != "codex")
        {
            if let Some(native_session_id) = native_session_id.as_deref() {
                crate::codex_session_store::block_native_label_refresh(id, native_session_id);
            } else {
                crate::codex_session_store::clear_native_label_refresh_block(id);
            }
        }
        crate::codex_session_store::invalidate_label_refresh_generation(id);
        let mut epochs = self.state.peon.label_epochs.write().unwrap();
        let epoch = epochs.entry(id.to_string()).or_insert(0);
        *epoch = epoch.saturating_add(1);
        self.state.peon.label_hint.write().unwrap().remove(id);
        self.state.peon.label_pending.write().unwrap().remove(id);

        if let Some(writes) = self.sql_writes() {
            let summary = expected_summary.map(metadata::SummaryWritePosition::seen);
            self.reset_topic_sql(writes, id, summary, *epoch);
            return true;
        }
        let ws_guard = self.state.workspace.lock().unwrap();
        // Retain the live ownership check through the durable write and mirror.
        let mut summary_sessions = expected_summary.map(|_| self.state.sessions.lock().unwrap());
        let expected_summary = expected_summary.filter(|_| {
            summary_sessions
                .as_ref()
                .and_then(|sessions| sessions.get(id))
                .is_some_and(crate::runtime::observed_status::can_clear_input_summary)
        });
        let mut cleared_summary = None;
        if let Some(ref ws) = *ws_guard {
            match ws
                .metadata
                .apply_attention(id, || AttentionMutation::ResetTopic {
                    summary: ws.metadata.unreplaced_summary(id, expected_summary),
                    keep_label: false,
                }) {
                Ok((Some(saved), effect)) => {
                    placeholder.clone_from(&saved.metadata.label);
                    if matches!(
                        effect,
                        AttentionEffect::Topic {
                            summary_cleared: true,
                            ..
                        }
                    ) {
                        cleared_summary = Some(saved.metadata);
                    }
                }
                Err(SessionTransactionError::Io(error))
                    if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return false,
                Ok(_) => {}
            }
        }
        if let Some(handle) = summary_sessions
            .get_or_insert_with(|| self.state.sessions.lock().unwrap())
            .get_mut(id)
        {
            handle.info.label = placeholder;
            if let Some(saved) = cleared_summary {
                crate::runtime::observed_status::mirror_current_summary(&mut handle.info, &saved);
            }
        }

        true
    }

    /// Opens the narrow Codex identity-replacement window before a confirmed
    /// reset command is written to the PTY. Codex can report its one
    /// `SessionStart(source=clear)` hook before the PTY write acknowledgement
    /// returns, so this must run before dispatch. Returns false when there is
    /// no current Codex native identity to replace.
    pub(crate) fn prepare_codex_identity_reset(&self, id: &str) -> bool {
        let previous_native_session_id = self
            .harness_identity(id)
            .filter(|(harness, _)| harness == "codex")
            .and_then(|(_, native_session_id)| native_session_id);
        let Some(native_session_id) = previous_native_session_id else {
            return false;
        };
        crate::codex_session_store::block_native_label_refresh(id, &native_session_id);
        if let Some(tracker) = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .and_then(|handle| handle.runtime.native_approval.as_mut())
        {
            tracker.identity_changed();
        }
        true
    }

    /// Closes a pre-dispatch Codex identity-replacement window when the PTY
    /// rejected the reset input.
    pub(crate) fn cancel_codex_identity_reset(&self, id: &str) {
        crate::codex_session_store::clear_native_label_refresh_block(id);
    }

    pub(crate) fn prepare_prompt_identity_reset(&self, id: &str, command: &str) -> bool {
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        let Some((harness_id, _)) = self.harness_identity(id) else {
            return false;
        };
        crate::runtime::prompt_authority::registry().reserve_reset(id, &harness_id, command)
    }

    pub(crate) fn commit_prompt_identity_reset(&self, id: &str) {
        self.commit_prompt_identity_reset_with_retry(id, true);
    }

    pub(crate) fn commit_prompt_identity_reset_after_input(&self, id: &str) {
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        if let Some(input_sequence) = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|handle| handle.runtime.committed_input_sequence)
        {
            crate::runtime::prompt_authority::registry()
                .note_reset_submission_input_sequence(id, input_sequence);
        }
        self.commit_prompt_identity_reset_under_transition_with_retry(id, true);
    }

    fn commit_prompt_identity_reset_with_retry(&self, id: &str, schedule_retry: bool) {
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        self.commit_prompt_identity_reset_under_transition_with_retry(id, schedule_retry);
    }

    pub(crate) fn commit_prompt_identity_reset_under_transition(&self, id: &str) {
        self.commit_prompt_identity_reset_under_transition_with_retry(id, true);
    }

    fn prompt_identity_candidate_is_persisted(&self, id: &str, native_session_id: &str) -> bool {
        self.state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|workspace| workspace.metadata.read_session(id))
            .and_then(|metadata| metadata.resume)
            .and_then(|resume| resume.harness_session_id)
            .is_some_and(|persisted_id| persisted_id == native_session_id)
    }

    fn persist_prompt_identity_reset_candidate(
        &self,
        id: &str,
        candidate: Option<&str>,
        source: &str,
        event: &str,
        lifecycle_source: &str,
    ) -> bool {
        let Some(native_session_id) = candidate else {
            let result = self
                .state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .map(|workspace| workspace.metadata.retire_prompt_authority_native_id(id));
            if !matches!(
                result,
                Some(
                    metadata::AttentionMergeResult::Accepted
                        | metadata::AttentionMergeResult::Ignored
                )
            ) {
                return false;
            }
            if let Some(resume) = self
                .state
                .sessions
                .lock()
                .unwrap()
                .get_mut(id)
                .and_then(|handle| handle.info.resume.as_mut())
            {
                resume.harness_session_id = None;
            }
            return true;
        };
        if self.prompt_identity_candidate_is_persisted(id, native_session_id) {
            return true;
        }
        let _ = self.report_harness_session_with_codex_context(
            id,
            metadata::HarnessSessionReport {
                harness_session_id: native_session_id.to_string(),
                source: source.into(),
                confidence: 0.98,
            },
            Some(lifecycle_source),
            Some(event),
            true,
        );
        self.prompt_identity_candidate_is_persisted(id, native_session_id)
    }

    fn apply_reset_prompt_tuple_clear(&self, id: &str, schedule_retry: bool) -> bool {
        if self.clear_prompt_authority_tuple(id).is_err() {
            self.mark_prompt_identity_reset_pending(id, schedule_retry);
            return false;
        }
        if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(id) {
            handle.runtime.prompt_tuple_clear_pending = false;
        }
        crate::runtime::prompt_authority::registry().mark_reset_prompt_tuple_clear_applied(id)
    }

    fn commit_prompt_identity_reset_under_transition_with_retry(
        &self,
        id: &str,
        schedule_retry: bool,
    ) {
        let authority = crate::runtime::prompt_authority::registry();
        let Some(candidate) = authority.acknowledge_reset(id) else {
            return;
        };
        if let Some(writes) = self.sql_writes() {
            return self.settle_prompt_reset_sql(writes, id, schedule_retry);
        }
        let harness_id = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|workspace| workspace.metadata.read_session(id))
            .map(|metadata| metadata.harness);
        let (source, event, lifecycle_source) = match harness_id.as_deref() {
            Some("claude-code") => ("claude_hook", "SessionStart", "clear"),
            Some("copilot") => ("copilot_hook", "sessionStart", "new"),
            _ => return,
        };
        if !self.persist_prompt_identity_reset_candidate(
            id,
            candidate.as_deref(),
            source,
            event,
            lifecycle_source,
        ) {
            self.mark_prompt_identity_reset_pending(id, schedule_retry);
            return;
        }
        if !authority.reset_prompt_tuple_clear_applied(id)
            && !self.apply_reset_prompt_tuple_clear(id, schedule_retry)
        {
            return;
        }
        let Some(commit) = authority.complete_reset(id) else {
            return;
        };
        let Some(queued) = commit.queued_prompt_wait else {
            return;
        };
        if self.apply_queued_prompt_wait(id, &queued, commit.reset_submission_input_sequence) {
            authority.finish_queued_prompt_wait(id, queued.receipt_sequence);
        } else if schedule_retry {
            self.schedule_prompt_identity_reset_retry(id);
        }
    }

    fn mark_prompt_identity_reset_pending(&self, id: &str, schedule_retry: bool) {
        crate::runtime::prompt_authority::registry().deactivate_for_reset(id);
        let user_owned = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .map_or(Ok(false), |workspace| {
                workspace.metadata.attention_is_user_owned(id)
            });
        if let Some(handle) = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .filter(|_| !matches!(user_owned, Ok(true)))
        {
            handle.runtime.prompt_tuple_clear_pending = true;
            if user_owned.is_ok() {
                crate::runtime::observed_status::clear_live_attention_tuple(handle, None);
            }
        }
        if schedule_retry {
            self.schedule_prompt_identity_reset_retry(id);
        }
    }

    fn schedule_prompt_identity_reset_retry(&self, id: &str) {
        let identity = {
            let sessions = self.state.sessions.lock().unwrap();
            let Some(handle) = sessions.get(id) else {
                return;
            };
            handle.runtime.identity()
        };
        let authority = crate::runtime::prompt_authority::registry();
        if !authority.schedule_reset_retry(id) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            authority.finish_reset_retry(id);
            return;
        };
        let state = self.state.clone();
        let session_id = id.to_string();
        runtime.spawn(async move {
            let mut delay = std::time::Duration::from_millis(100);
            loop {
                tokio::time::sleep(delay).await;
                let worker_state = state.clone();
                let worker_id = session_id.clone();
                let worker_identity = identity.clone();
                let attempt = tokio::task::spawn_blocking(move || {
                    crate::runtime::terminal_runtime::with_current_runtime_input_as(
                        &worker_state,
                        &worker_id,
                        &worker_identity,
                        crate::input_fence_metrics::FenceHolder::BackgroundRuntime,
                        || {
                            let authority = crate::runtime::prompt_authority::registry();
                            if authority.reset_commit_pending(&worker_id) {
                                SessionApplication::new(worker_state.clone())
                                    .commit_prompt_identity_reset_with_retry(&worker_id, false);
                            }
                            let pending = authority.reset_commit_pending(&worker_id);
                            let restart = !pending && authority.finish_reset_retry(&worker_id);
                            (pending, restart)
                        },
                    )
                }).await;
                match attempt {
                    Ok(Some((true, _))) => delay = (delay * 2).min(std::time::Duration::from_secs(5)),
                    Ok(Some((false, true))) => delay = std::time::Duration::from_millis(100),
                    Ok(_) => break,
                    Err(error) => {
                        tracing::warn!(session_id = %session_id, %error, "prompt reset retry task failed");
                        break;
                    }
                }
            }
        });
    }

    fn schedule_prompt_tuple_clear_retry(&self, id: &str) {
        let workspace_path = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|workspace| workspace.path.clone());
        let Some(workspace_path) = workspace_path else {
            return;
        };
        let runtime_identity = {
            let mut sessions = self.state.sessions.lock().unwrap();
            let Some(handle) = sessions.get_mut(id).filter(|handle| {
                handle.info.lifecycle == "alive" && handle.info.lifecycle_phase == "active"
            }) else {
                return;
            };
            if !handle.runtime.prompt_tuple_clear_pending
                || handle.runtime.prompt_tuple_clear_retry_scheduled
            {
                return;
            }
            handle.runtime.prompt_tuple_clear_retry_scheduled = true;
            handle.runtime.identity()
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(id) {
                if handle.runtime.matches_identity(&runtime_identity) {
                    handle.runtime.prompt_tuple_clear_retry_scheduled = false;
                }
            }
            return;
        };
        let state = self.state.clone();
        let session_id = id.to_string();
        runtime.spawn(async move {
            let mut delay = std::time::Duration::from_millis(250);
            loop {
                tokio::time::sleep(delay).await;
                if !SessionApplication::new(state.clone()).retry_prompt_tuple_clear_once(
                    &session_id,
                    &runtime_identity,
                    &workspace_path,
                ) {
                    break;
                }
                delay = (delay * 2).min(std::time::Duration::from_secs(5));
            }
        });
    }

    fn retry_prompt_tuple_clear_once(
        &self,
        id: &str,
        runtime_identity: &crate::runtime::session_runtime::RuntimeIdentity,
        workspace_path: &std::path::Path,
    ) -> bool {
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard
            .as_ref()
            .filter(|workspace| workspace.path == workspace_path)
        else {
            if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(id) {
                if handle.runtime.matches_identity(runtime_identity) {
                    handle.runtime.prompt_tuple_clear_retry_scheduled = false;
                }
            }
            return false;
        };
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions.get_mut(id) else {
            return false;
        };
        if !handle.runtime.matches_identity(runtime_identity)
            || handle.info.lifecycle != "alive"
            || handle.info.lifecycle_phase != "active"
        {
            if handle.runtime.matches_identity(runtime_identity) {
                handle.runtime.prompt_tuple_clear_retry_scheduled = false;
            }
            return false;
        }
        if !handle.runtime.prompt_tuple_clear_pending {
            handle.runtime.prompt_tuple_clear_retry_scheduled = false;
            return false;
        }
        let user_owned = workspace
            .metadata
            .read_session(id)
            .is_some_and(|metadata| metadata.attention_source() == "user");
        if !user_owned
            && !matches!(
                workspace.metadata.clear_prompt_authority_tuple(id),
                metadata::AttentionMergeResult::Accepted | metadata::AttentionMergeResult::Ignored
            )
        {
            return true;
        }
        handle.runtime.prompt_tuple_clear_pending = false;
        handle.runtime.prompt_tuple_clear_retry_scheduled = false;
        drop(sessions);
        drop(workspace_guard);
        if crate::runtime::prompt_authority::registry().reset_commit_pending(id) {
            self.commit_prompt_identity_reset_under_transition_with_retry(id, true);
        }
        false
    }

    fn apply_queued_prompt_wait(
        &self,
        id: &str,
        queued: &crate::runtime::prompt_authority::QueuedPromptWait,
        reset_submission_input_sequence: Option<u64>,
    ) -> bool {
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return false;
        };
        let Some(metadata) = workspace.metadata.read_session(id) else {
            return false;
        };
        let harness_id = metadata.harness.clone();
        let Some((_, generation)) =
            crate::runtime::prompt_authority::registry().generation_for_launch(id)
        else {
            return false;
        };
        let Some(native_id) = metadata
            .resume
            .as_ref()
            .and_then(|resume| resume.harness_session_id.as_deref())
        else {
            return false;
        };
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions.get_mut(id).filter(|handle| {
            handle.info.lifecycle == "alive" && handle.info.lifecycle_phase == "active"
        }) else {
            return false;
        };
        if queued.superseded_by_committed_input(
            handle.runtime.committed_input_sequence,
            reset_submission_input_sequence,
        ) {
            return true;
        }
        let authority = crate::runtime::prompt_authority::registry();
        if !authority.native_id_matches(id, &harness_id, &generation, native_id) {
            return false;
        }
        let committed = match workspace.metadata.merge_prompt_authority_wait_record(id) {
            Ok(record) => record,
            Err(metadata::AttentionMergeResult::Ignored) => return true,
            Err(_) => return false,
        };
        if !authority.activate(id, &harness_id, &generation, native_id) {
            return false;
        }
        publish_queued_prompt_wait(
            &self.state,
            id,
            handle,
            committed.as_ref().map(|committed| &committed.metadata),
            queued,
        );
        true
    }

    pub(crate) fn cancel_prompt_identity_reset(&self, id: &str) {
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        crate::runtime::prompt_authority::registry().cancel_reset(id);
    }

    #[cfg(test)]
    pub(crate) fn revoke_prompt_authority_for_harness(
        &self,
        harness_id: &str,
    ) -> Result<(), SessionError> {
        let workspace_path = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|workspace| workspace.path.clone());
        let Some(workspace_path) = workspace_path else {
            return Ok(());
        };
        let snapshot = self.snapshot_prompt_authority_for_harness(harness_id, &workspace_path);
        self.revoke_prompt_authority_snapshot(snapshot)
    }

    fn session_matches_harness(handle: &SessionHandle, harness_id: &str) -> bool {
        handle.info.harness_id.as_deref() == Some(harness_id)
            || handle.info.harness.as_deref() == Some(harness_id)
    }

    fn native_claude_tuple(handle: &SessionHandle) -> bool {
        handle.runtime.claude_native
            && handle.info.attention_source() == Some("process")
            && matches!(
                handle.info.attention.as_deref(),
                Some("working" | "idle" | "unknown")
            )
    }

    fn revoke_session_prompt_authority_locked(
        workspace: &WorkspaceState,
        session_id: &str,
        generation: &str,
        handle: &mut SessionHandle,
    ) -> bool {
        let authority = crate::runtime::prompt_authority::registry();
        let active = authority.is_active(session_id) || Self::native_claude_tuple(handle);
        let user_owned = workspace.metadata.attention_is_user_owned(session_id);
        authority.revoke(session_id, generation);
        if !active || matches!(user_owned, Ok(true)) {
            return false;
        }
        if user_owned.is_err() {
            // Report and retry, but keep a live tuple the user may own.
            handle.runtime.prompt_tuple_clear_pending = true;
            return true;
        }
        let clear_result = workspace.metadata.clear_prompt_authority_tuple(session_id);
        let persistence_failed = !matches!(
            clear_result,
            metadata::AttentionMergeResult::Accepted | metadata::AttentionMergeResult::Ignored
        );
        if persistence_failed {
            handle.runtime.prompt_tuple_clear_pending = true;
        }
        crate::runtime::observed_status::clear_live_attention_tuple(handle, None);
        persistence_failed
    }

    pub(crate) fn snapshot_prompt_authority_for_harness(
        &self,
        harness_id: &str,
        workspace_path: &std::path::Path,
    ) -> PromptAuthorityRevokeSnapshot {
        let sessions = self.state.sessions.lock().unwrap();
        let targets = sessions
            .iter()
            .filter(|(_, handle)| Self::session_matches_harness(handle, harness_id))
            .filter_map(|(session_id, _)| {
                crate::runtime::prompt_authority::registry()
                    .generation_for_launch(session_id)
                    .map(|(_, generation)| (session_id.clone(), harness_id.to_string(), generation))
            })
            .collect();
        PromptAuthorityRevokeSnapshot {
            workspace_path: workspace_path.to_path_buf(),
            targets,
        }
    }

    pub(crate) fn revoke_prompt_authority_snapshot(
        &self,
        snapshot: PromptAuthorityRevokeSnapshot,
    ) -> Result<(), SessionError> {
        let transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return Ok(());
        };
        if workspace.path != snapshot.workspace_path {
            return Ok(());
        }
        let mut sessions = self.state.sessions.lock().unwrap();
        let sql = sql_writes::SessionWrites::for_workspace(&self.state, workspace);
        let mut persistence_failed = false;
        let mut retry_ids = Vec::new();
        for (session_id, harness_id, generation) in snapshot.targets {
            let Some(handle) = sessions
                .get_mut(&session_id)
                .filter(|handle| Self::session_matches_harness(handle, &harness_id))
            else {
                continue;
            };
            if !crate::runtime::prompt_authority::registry().generation_matches(
                &session_id,
                &harness_id,
                &generation,
            ) {
                continue;
            }
            if let Some(writes) = &sql {
                self.revoke_prompt_authority_sql(writes, &session_id, &generation, handle);
                continue;
            }
            if Self::revoke_session_prompt_authority_locked(
                workspace,
                &session_id,
                &generation,
                handle,
            ) {
                persistence_failed = true;
                retry_ids.push(session_id);
            }
        }
        drop(sessions);
        drop(workspace_guard);
        drop(transition);
        for session_id in retry_ids {
            self.schedule_prompt_tuple_clear_retry(&session_id);
        }
        if persistence_failed {
            Err(SessionError::Internal("application operation failed"))
        } else {
            Ok(())
        }
    }

    pub(crate) fn clear_prompt_authority_tuple(&self, id: &str) -> Result<(), SessionError> {
        let workspace = self.state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
        if workspace
            .metadata
            .read_session(id)
            .is_some_and(|metadata| metadata.attention_source() == "user")
        {
            return Ok(());
        }
        match workspace.metadata.clear_prompt_authority_tuple(id) {
            metadata::AttentionMergeResult::Accepted => {}
            metadata::AttentionMergeResult::NotFound => return Err(SessionError::NotFound),
            metadata::AttentionMergeResult::PersistFailed => {
                return Err(SessionError::Internal("application operation failed"));
            }
            metadata::AttentionMergeResult::Ignored => return Err(SessionError::EmptyBadRequest),
        }
        if workspace
            .metadata
            .read_session(id)
            .is_some_and(|metadata| metadata.attention_source() != "user")
        {
            if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(id) {
                let provenance = workspace
                    .metadata
                    .read_session(id)
                    .map(|stored| stored.provenance);
                crate::runtime::observed_status::clear_live_attention_tuple(handle, provenance);
            }
        }
        Ok(())
    }

    /// Returns whether `line` exactly names a label-reset command declared by
    /// the session's persisted harness. The workspace lock is released before
    /// consulting the harness catalog so the two stores never overlap.
    pub(crate) fn is_persisted_harness_label_reset(&self, id: &str, line: &str) -> bool {
        let Some((harness_id, _)) = self.harness_identity(id) else {
            return false;
        };
        if harness_id.is_empty() {
            return false;
        }

        let trimmed = line.trim();
        let registry = self
            .state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned");
        registry.get(&harness_id).is_some_and(|harness| {
            harness
                .definition
                .label_reset_commands
                .iter()
                .any(|command| command == trimmed)
        })
    }

    /// Clears runtime and conversation tracking after a session is deleted.
    /// Call after releasing session/workspace guards, just as for end cleanup.
    /// Unlike ordinary end, forget also discards queued label work and epochs.
    pub(crate) fn clear_forgotten_session_tracking(&self, id: &str) {
        self.clear_ended_session_tracking(id);
        self.state.peon.label_epochs.write().unwrap().remove(id);
        self.state.peon.label_hint.write().unwrap().remove(id);
        self.state.peon.label_pending.write().unwrap().remove(id);
    }

    /// Clears runtime-owned state once a session's PTY process is gone.
    /// Label epochs and queued label work remain because ended sessions can be
    /// resumed and still belong to the current conversation.
    pub(crate) fn clear_ended_session_tracking(&self, id: &str) {
        self.clear_ended_session_tracking_with_identity(id, None);
    }

    pub(crate) fn clear_ended_session_tracking_for_runtime(
        &self,
        id: &str,
        runtime_identity: &crate::runtime::session_runtime::RuntimeIdentity,
    ) {
        self.clear_ended_session_tracking_with_identity(id, Some(runtime_identity));
    }

    fn clear_ended_session_tracking_with_identity(
        &self,
        id: &str,
        runtime_identity: Option<&crate::runtime::session_runtime::RuntimeIdentity>,
    ) {
        crate::runtime::session_runtime::close_runtime_generation(
            &self.state,
            id,
            runtime_identity.map(|identity| identity.run_generation),
        );
        // Do not hold sessions while invalidation waits for in_flight. Peon
        // scans take in_flight before sessions when selecting work.
        let owns_runtime_diagnostics = self
            .state
            .peon
            .invalidate_diagnostic_attempt(id, runtime_identity);
        if runtime_identity.is_some() && !owns_runtime_diagnostics {
            return;
        }
        crate::codex_session_store::clear_label_refresh_generation(id);
        crate::codex_session_store::clear_native_label_refresh_block(id);
        self.state.peon.last_output.write().unwrap().remove(id);
        self.state.peon.last_inference.write().unwrap().remove(id);
        self.state.peon.input_buf.write().unwrap().remove(id);
        self.state.peon.reported_cwd.write().unwrap().remove(id);
        self.state.session_pids.lock().unwrap().remove(id);
        // ADR 0042: a dead session's reporting capability must stop working
        // immediately, even if a caller captured the token beforehand.
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
        crate::runtime::prompt_authority::registry().remove(id);
    }

    /// Persists a validated Peon input label while preventing a reset from
    /// racing between the durable and live projections.
    #[cfg(test)]
    pub(crate) fn persist_input_label_for_test(
        &self,
        id: &str,
        label: String,
        captured_epoch: u64,
    ) -> bool {
        let epochs = self.state.peon.label_epochs.read().unwrap();
        let current_epoch = epochs.get(id).copied().unwrap_or(0);
        if captured_epoch != current_epoch {
            return false;
        }

        let ws_guard = self.state.workspace.lock().unwrap();
        let Some(mut updated) =
            persist_peon_input_label_metadata(ws_guard.as_ref(), id, &label, false, false)
        else {
            return false;
        };
        if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(id) {
            handle.info.label = label;
            updated = true;
        }
        updated
    }

    #[cfg(test)]
    pub(crate) fn persist_input_label(
        &self,
        context: &crate::runtime::peon_runtime::AttemptContextView,
        label: String,
        captured_epoch: u64,
        from_initial_prompt: bool,
        contextual: bool,
    ) -> bool {
        self.persist_admitted_input_label(
            context,
            label,
            captured_epoch,
            from_initial_prompt,
            contextual,
            || true,
        )
    }

    /// `still_admitted` repeats the caller's privacy check after a SQL write has
    /// waited. JSON writes at once, right after the caller's own check.
    pub(crate) fn persist_admitted_input_label(
        &self,
        context: &crate::runtime::peon_runtime::AttemptContextView,
        label: String,
        captured_epoch: u64,
        from_initial_prompt: bool,
        contextual: bool,
        still_admitted: impl FnOnce() -> bool + Send + 'static,
    ) -> bool {
        let id = context.session_id();
        if let Some(writes) = self.sql_writes() {
            return self.persist_input_label_sql(
                writes,
                context.clone(),
                label,
                captured_epoch,
                from_initial_prompt,
                contextual,
                still_admitted,
            );
        }
        let epochs = self.state.peon.label_epochs.read().unwrap();
        let current_epoch = epochs.get(id).copied().unwrap_or(0);
        if captured_epoch != current_epoch {
            return false;
        }

        let ws_guard = self.state.workspace.lock().unwrap();
        let mut sessions = self.state.sessions.lock().unwrap();
        if !sessions
            .get(id)
            .is_some_and(|handle| context.is_current_with_session(handle))
        {
            return false;
        }
        let Some(metadata_updated) = persist_peon_input_label_metadata(
            ws_guard.as_ref(),
            id,
            &label,
            from_initial_prompt,
            contextual,
        ) else {
            return false;
        };
        let mut updated = metadata_updated;
        if let Some(handle) = sessions.get_mut(id) {
            handle.info.label = label;
            updated = true;
        }
        updated
    }

    pub(crate) fn persist_codex_label_for_runtime(
        &self,
        id: &str,
        native_session_id: &str,
        label: String,
        runtime_identity: &crate::runtime::session_runtime::RuntimeIdentity,
        expected_refresh_generation: u64,
        completion: Option<&identity_completion::Completion>,
    ) -> bool {
        if crate::codex_session_store::native_label_refresh_is_blocked(id, native_session_id) {
            return false;
        }
        crate::codex_session_store::with_label_refresh_generation(
            id,
            expected_refresh_generation,
            || {
                let ws_guard = self.state.workspace.lock().unwrap();
                let Some(ws) = ws_guard.as_ref() else {
                    return false;
                };
                let mut sessions = self.state.sessions.lock().unwrap();
                let Some(handle) = sessions.get_mut(id) else {
                    return false;
                };
                if !handle.runtime.matches_identity(runtime_identity)
                    || handle.info.lifecycle_phase != "active"
                    || handle.info.harness.as_deref() != Some("codex")
                    || completion.is_some_and(|report| {
                        !report.can_refresh_codex_label(&self.state, ws, handle, native_session_id)
                    })
                {
                    return false;
                }

                let mut unchanged = false;
                let saved = ws
                    .metadata
                    .mutate_session_optional(id, WriteScope::NONE, |meta| {
                        let decision = metadata::internal_mutations::apply_codex_label(
                            meta,
                            native_session_id,
                            &label,
                        )?;
                        unchanged = matches!(
                            decision.disposition,
                            metadata::internal_mutations::Disposition::NativeLabel {
                                accepted: true
                            }
                        ) && decision.scope.is_none();
                        Ok(decision.scope.is_some())
                    });
                if !(matches!(saved, Ok(Some(_))) || (unchanged && matches!(saved, Ok(None)))) {
                    return false;
                }
                handle.info.label = label;
                true
            },
        )
        .unwrap_or(false)
    }

    #[cfg(test)]
    pub(crate) fn open_workspace(
        &self,
        path: PathBuf,
        fixture_storage_root: &Path,
    ) -> Result<WorkspaceSnapshot, SessionError> {
        let identity = WorkspaceIdentity::resolve(&path)
            .map_err(|_| SessionError::BadRequest("not a directory"))?;
        self.open_workspace_with_identity_in_fixture_root(identity, fixture_storage_root)
    }

    #[cfg(test)]
    pub(crate) fn open_workspace_with_identity_in_fixture_root(
        &self,
        identity: WorkspaceIdentity,
        fixture_storage_root: &Path,
    ) -> Result<WorkspaceSnapshot, SessionError> {
        let metadata_root = crate::workspace_runtime::fixture_workspace_metadata_dir(
            fixture_storage_root,
            identity.canonical_path(),
        );
        self.open_workspace_inner(identity, None, None, Some(&metadata_root))
    }

    /// Opens either storage format. A retained task owns the work, so a lost
    /// caller cannot leave a workspace adopted without its startup recovery.
    pub(crate) async fn open_workspace_with_identity(
        &self,
        identity: WorkspaceIdentity,
        allow_activated: bool,
        #[cfg(test)] fixture_storage_root: Option<PathBuf>,
    ) -> Result<WorkspaceSnapshot, SessionError> {
        #[cfg(test)]
        let metadata_root = fixture_storage_root.map(|root| {
            crate::workspace_runtime::fixture_workspace_metadata_dir(
                &root,
                identity.canonical_path(),
            )
        });
        let state = self.state.clone();
        tokio::spawn(async move {
            // The store must not be awaited while the projection fence is held,
            // so SQLite owners are ready before the ordinary path takes it.
            #[cfg(any(test, feature = "sqlite-activation"))]
            let mut opening = match allow_activated {
                true => Some(sql_writes::activated::begin_opening(identity.canonical_path()).await),
                false => None,
            };
            #[cfg(any(test, feature = "sqlite-activation"))]
            let activated = if allow_activated {
                #[cfg(test)]
                let root = metadata_root.clone();
                #[cfg(not(test))]
                let root = None;
                let root = root
                    .or_else(|| orkworks_global_dir(identity.canonical_path()))
                    .ok_or(SessionError::Internal("no home directory"))?;
                sql_writes::activated::prepare(&state, &identity, &root).await?
            } else {
                None
            };
            #[cfg(not(any(test, feature = "sqlite-activation")))]
            let activated = {
                let _ = allow_activated;
                None
            };
            #[cfg(any(test, feature = "sqlite-activation"))]
            let path = identity.canonical_path().to_path_buf();
            #[cfg(any(test, feature = "sqlite-activation"))]
            let opened = activated
                .as_ref()
                .map(|activated| (activated.store.clone(), activated.reused));
            #[cfg(any(test, feature = "sqlite-activation"))]
            let unsettled = activated
                .as_ref()
                .map(|activated| activated.unsettled.clone())
                .unwrap_or_default();
            let application = SessionApplication::new(state.clone());
            let adopted = tokio::task::spawn_blocking(move || {
                application.open_workspace_inner(
                    identity,
                    activated,
                    #[cfg(test)]
                    None,
                    #[cfg(test)]
                    metadata_root.as_deref(),
                )
            })
            .await
            .unwrap_or(Err(WORKSPACE_OPEN_INTERRUPTED));
            #[cfg(any(test, feature = "sqlite-activation"))]
            if let (Some(opening), Some((store, reused))) = (opening.as_mut(), opened) {
                if adopted.is_ok() {
                    let unsettled = std::mem::take(&mut *unsettled.lock().unwrap());
                    sql_writes::activated::start_recovery(opening, path, state, store, unsettled);
                } else if !reused && !sql_writes::activated::is_current(&state, &store) {
                    let _ = store.close_briefly().await;
                }
            }
            adopted
        })
        .await
        .unwrap_or(Err(WORKSPACE_OPEN_INTERRUPTED))
    }

    /// Its worker keeps the old workspace's lease until it settles, so give it a
    /// bounded wait before a quick switch back can meet that lease.
    fn settle_retired_store(&self, store: Arc<crate::session_store::SessionStore>) {
        let still_current = {
            let workspace = self.state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .and_then(|ws| ws.metadata.sql_store())
                .is_some_and(|current| Arc::ptr_eq(current, &store))
        };
        if still_current {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            if runtime.block_on(store.close_briefly()).is_err() {
                tracing::warn!("the previous workspace's session store is still closing");
            }
        }
    }

    /// The owners prepared before the fence must still be the ones to adopt.
    fn admit_activated_lease(
        &self,
        activated: &ActivatedStorage,
        identity: &WorkspaceIdentity,
        path: &Path,
        global_dir: &Path,
    ) -> Result<Arc<WorkspaceLease>, SessionError> {
        let same_owner = {
            let workspace = self.state.workspace.lock().unwrap();
            let current = workspace.as_ref().filter(|ws| ws.path == path);
            match current {
                Some(ws) => {
                    ws.metadata
                        .sql_store()
                        .is_some_and(|store| Arc::ptr_eq(store, &activated.store))
                        && activated.reused
                        && ws
                            .lease
                            .as_ref()
                            .is_some_and(|lease| Arc::ptr_eq(lease, &activated.lease))
                }
                None => !activated.reused,
            }
        };
        if !same_owner {
            return Err(SessionError::Conflict);
        }
        activated
            .lease
            .validate_root_directory(global_dir)
            .map_err(|_| storage_unavailable())?;
        identity
            .revalidate()
            .map_err(|_| SessionError::BadRequest("workspace identity changed before adoption"))?;
        Ok(activated.lease.clone())
    }

    fn open_workspace_inner(
        &self,
        identity: WorkspaceIdentity,
        activated: Option<ActivatedStorage>,
        #[cfg(test)] after_harness_snapshot: Option<&dyn Fn()>,
        #[cfg(test)] fixture_metadata_root: Option<&Path>,
    ) -> Result<WorkspaceSnapshot, SessionError> {
        struct RetiredWorkspace<'a> {
            brain_analysis: &'a crate::taskmaster::brain_analysis::BrainAnalysisManager,
            workspace: Option<WorkspaceState>,
        }
        impl Drop for RetiredWorkspace<'_> {
            fn drop(&mut self) {
                if let Some(ws) = self.workspace.take() {
                    self.brain_analysis
                        .cancel_and_drain(&ws.path, ws.workflow_observations.instance_id());
                    drop(ws);
                }
            }
        }
        // Retired resources outlive projection admission on success and errors.
        let before;
        let revocation;
        let mut retired = RetiredWorkspace {
            brain_analysis: &self.state.brain_analysis,
            workspace: None,
        };
        let path = identity.canonical_path().to_path_buf();
        // Tests may supply an owned synthetic directory instead of mutating
        // process-wide HOME (which is not the Windows native home resolver).
        #[cfg(test)]
        let global_dir = match fixture_metadata_root {
            Some(root) => root.to_path_buf(),
            None => {
                orkworks_global_dir(&path).ok_or(SessionError::Internal("no home directory"))?
            }
        };
        #[cfg(not(test))]
        let global_dir =
            orkworks_global_dir(&path).ok_or(SessionError::Internal("no home directory"))?;
        // Every owner of an activated workspace must name its directory alike.
        let global_dir = match &activated {
            Some(activated) => activated.store.location().0.to_path_buf(),
            None => global_dir,
        };

        #[cfg(all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        ))]
        let adoption = self
            .state
            .brain_analysis
            .reserve_workspace_adoption(&path, &global_dir)?;

        // Harness snapshot publication and all preparation share the same fence
        // as catalog mutations. The HTTP boundary delegates this single owner.
        let projection = self
            .state
            .lock_projection_fence_result(
                crate::input_fence_metrics::FenceHolder::SessionApplication,
            )
            .map_err(|error| {
                tracing::error!(%error, "workspace update blocked by poisoned projection lock");
                SessionError::Internal("application operation failed")
            })?;
        let workspace_lease = match &activated {
            Some(activated) => {
                self.admit_activated_lease(activated, &identity, &path, &global_dir)?
            }
            None => self.acquire_workspace_lease(&identity, &path, &global_dir)?,
        };
        // Before the first write: later store preflights would refuse some of
        // this evidence, but only after directories and migration had run.
        let storage = match &activated {
            Some(_) => SessionStorage::ActivatedSql,
            None => crate::session_store::select_session_storage(&global_dir)
                .map_err(|_| storage_unavailable())?,
        };
        let mut store =
            self.prepare_workspace_metadata_store(&path, &global_dir, storage, &workspace_lease);
        if let Some(activated) = &activated {
            store.attach_sql_store(activated.store.clone());
        }
        let normalized = self.normalize_workspace_harnesses(
            &path,
            &global_dir,
            &store,
            #[cfg(test)]
            after_harness_snapshot,
        )?;
        let recommendation_store = match &activated {
            Some(activated) => activated.recommendation_store.clone(),
            None => self.preflight_workspace_stores(&global_dir, &store)?,
        };

        (before, revocation) = {
            let workspace = self.state.workspace.lock().unwrap();
            (
                workspace
                    .as_ref()
                    .map(|ws| (ws.metadata.session_reader(), ws.lease.clone())),
                workspace
                    .as_ref()
                    .and_then(|ws| ws.evaluation_revocation.clone()),
            )
        };
        if let Some(handle) = &revocation {
            handle.close();
        }
        let mut workspace = self.state.workspace.lock().unwrap();
        if !workspace_state_unchanged(&before, workspace.as_ref()) {
            return Err(SessionError::Conflict);
        }
        // The preflight snapshot predates the lock-free evaluation close. Open
        // again under the writer fence so accepted observations, idempotency
        // entries and sequence counters cannot be lost at the exchange.
        let workflow_observations = match &activated {
            Some(activated) => activated.workflow_observations.clone(),
            None => {
                crate::workflow_observations::WorkflowObservationStore::open(global_dir.clone())
                    .map_err(|_| {
                        tracing::error!("failed to refresh workflow observation store");
                        SessionError::Internal("failed to open workflow observation store")
                    })?
            }
        };
        let _ = self.state.peon.evaluation_capture.revoke_all();
        retired.workspace = workspace.replace(WorkspaceState {
            adopted_identity: Some(Arc::new(identity)),
            evaluation_revocation: None,
            path: path.clone(),
            metadata: store,
            workflow_observations,
            recommendation_store,
            lease: Some(workspace_lease),
        });
        self.state
            .git_context_cache
            .lock()
            .expect("Git context cache lock poisoned")
            .clear();
        self.state.bump_harness_probe_generation();

        let adopted = workspace.as_ref().expect("workspace was just adopted");
        let live_ids = self.rebind_live_sessions(adopted);
        match &activated {
            None => self.reconcile_adopted_workspace_orphans(adopted, &live_ids)?,
            #[cfg(any(test, feature = "sqlite-activation"))]
            Some(activated) => activated
                .unsettled
                .lock()
                .unwrap()
                .retain(|orphan| !live_ids.contains(orphan.id())),
            #[cfg(not(any(test, feature = "sqlite-activation")))]
            Some(_) => {}
        }
        drop(workspace);

        let sql = activated.as_ref().map(|sql| &sql.recommendation_store);
        self.recover_workspace_taskmaster(&path, &global_dir, sql);
        crate::taskmaster::evaluator::schedule_evaluation(self.state.clone());
        if activated.is_none() {
            self.recover_workspace_image_context();
        }

        // Preserve the former HTTP admission fence through ordinary recovery,
        // then drop projection admission and retired workspace leases before
        // the bounded git scan subprocess runs.
        drop(projection);
        let retired_store = retired
            .workspace
            .as_ref()
            .and_then(|ws| ws.metadata.sql_store().cloned());
        drop(retired);
        if let Some(store) = retired_store {
            self.settle_retired_store(store);
        }
        #[cfg(all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        ))]
        drop(adoption);
        let git_context = git::detect(&path);
        Ok(WorkspaceSnapshot {
            canonical_path: path.display().to_string(),
            repo_root: git_context.repo_root,
            branch: git_context.branch,
            dirty: Some(git_context.dirty),
            last_active_session_id: normalized.last_active_session_id,
            active_harness_ids: normalized.active_harness_ids,
            active_harness_revision: normalized.active_harness_revision,
            integration_cleanup_keys: normalized.integration_cleanup_keys,
            is_sql: activated.is_some(),
        })
    }

    fn acquire_workspace_lease(
        &self,
        identity: &WorkspaceIdentity,
        path: &Path,
        global_dir: &Path,
    ) -> Result<Arc<WorkspaceLease>, SessionError> {
        let existing_lease = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .filter(|workspace| workspace.path == path)
            .and_then(|workspace| workspace.lease.clone());
        identity
            .revalidate()
            .map_err(|_| SessionError::BadRequest("workspace identity changed before adoption"))?;
        let workspace_lease = match existing_lease {
            Some(lease) => lease,
            None => {
                let lease = Arc::new(WorkspaceLease::acquire(global_dir).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::WouldBlock {
                        SessionError::Conflict
                    } else {
                        tracing::error!(error_kind = ?error.kind(), "failed to acquire workspace sidecar lease");
                        SessionError::Internal("failed to acquire workspace sidecar lease")
                    }
                })?);
                identity.revalidate().map_err(|_| {
                    SessionError::BadRequest("workspace identity changed before adoption")
                })?;
                lease
            }
        };
        identity
            .revalidate()
            .map_err(|_| SessionError::BadRequest("workspace identity changed before adoption"))?;
        Ok(workspace_lease)
    }

    fn prepare_workspace_metadata_store(
        &self,
        path: &Path,
        global_dir: &Path,
        storage: SessionStorage,
        workspace_lease: &Arc<WorkspaceLease>,
    ) -> metadata::MetadataStore {
        for dir in &["sessions", "events", "capacity", "skills"] {
            if *dir == "sessions" && storage.require_json().is_err() {
                continue;
            }
            if let Err(error) = std::fs::create_dir_all(global_dir.join(dir)) {
                tracing::warn!(error_kind = ?error.kind(), "failed to create metadata dir");
            }
        }
        crate::workspace_runtime::write_origin_file_if_absent(global_dir, path);

        self.state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .filter(|ws| {
                ws.path == path
                    && ws.metadata.root_path() == global_dir
                    && ws.metadata.session_storage() == storage
                    && ws
                        .lease
                        .as_ref()
                        .is_some_and(|lease| Arc::ptr_eq(lease, workspace_lease))
            })
            .map(|ws| ws.metadata.reopen_with_shared_workspace_memory())
            .unwrap_or_else(|| metadata::MetadataStore::with_storage(global_dir, storage))
    }

    fn normalize_workspace_harnesses(
        &self,
        path: &Path,
        global_dir: &Path,
        store: &metadata::MetadataStore,
        #[cfg(test)] after_harness_snapshot: Option<&dyn Fn()>,
    ) -> Result<NormalizedWorkspaceMemory, SessionError> {
        // A same-workspace reopen must not bypass an admitted memory edit.
        // Acquire before normalization reads, without waiting under projection.
        let memory_edit = store
            .edit_workspace_memory()
            .map_err(workspace_memory_error)?;
        // The legacy import copies JSON session records into this workspace.
        if store.session_storage().require_json().is_ok() {
            migration::migrate_if_needed(path, global_dir);
        }
        let harness_snapshot = self.state.harness_store.snapshot().map_err(|error| {
            tracing::error!(
                ?error,
                "failed to load harness configuration while opening workspace"
            );
            SessionError::Internal("failed to load harness configuration")
        })?;
        #[cfg(test)]
        if let Some(observe) = after_harness_snapshot {
            observe();
        }
        *self
            .state
            .harness_catalog
            .write()
            .expect("harness catalog lock poisoned") = harness_snapshot.registry.clone();
        self.state.providers.reconcile_harness_provider_settings();
        let mut memory = memory_edit
            .read()
            .map_err(workspace_memory_error)?
            .unwrap_or_default();
        let mut normalized_active_harness_ids = Vec::new();
        let mut seen_active_harness_ids = std::collections::HashSet::new();
        let mut integration_cleanup_keys = std::collections::BTreeSet::new();
        for harness in memory
            .active_harness_ids
            .iter()
            .filter_map(|id| harness_snapshot.registry.get(id))
        {
            let definition = &harness.definition;
            if !definition.retired && seen_active_harness_ids.insert(definition.id.as_str()) {
                normalized_active_harness_ids.push(definition.id.clone());
                continue;
            }
            integration_cleanup_keys.extend(
                definition
                    .integration
                    .as_ref()
                    .map(crate::harness::integration::integration_key),
            );
        }
        if memory.active_harness_ids != normalized_active_harness_ids {
            memory.active_harness_ids = normalized_active_harness_ids;
            memory.active_harness_revision = memory.active_harness_revision.saturating_add(1);
            memory_edit.write(&memory).map_err(workspace_memory_error)?;
        }
        Ok(NormalizedWorkspaceMemory {
            last_active_session_id: memory.last_active_session_id,
            active_harness_ids: memory.active_harness_ids,
            active_harness_revision: memory.active_harness_revision,
            integration_cleanup_keys,
        })
    }

    fn preflight_workspace_stores(
        &self,
        global_dir: &Path,
        store: &metadata::MetadataStore,
    ) -> Result<crate::taskmaster::store::RecommendationStore, SessionError> {
        // Ordinary store open may recover/rewrite graph files. Keep its existing
        // writer fence during preflight, then release it BEFORE evaluation
        // close. Refresh the cached workflow store at final adoption:
        // writers may accept observations while the evaluation cutoff waits.
        let _preparing_workspace = self.state.workspace.lock().unwrap();
        crate::workflow_observations::WorkflowObservationStore::open(global_dir.to_path_buf())
            .map_err(|_| {
                tracing::error!("failed to open workflow observation store");
                SessionError::Internal("failed to open workflow observation store")
            })?;
        let recommendation_store = crate::taskmaster::store::RecommendationStore::open(
            global_dir.to_path_buf(),
        )
        .map_err(|_| {
            tracing::error!("failed to open recommendation store");
            SessionError::Internal("failed to open recommendation store")
        })?;
        let retained_session_ids = store
            .read_all_sessions()
            .map_err(session_records_unavailable)?
            .into_iter()
            .map(|session| session.id)
            .collect::<std::collections::HashSet<_>>();
        recommendation_store
            .scrub_orphans(&retained_session_ids)
            .map_err(|_| {
                tracing::warn!("failed to scrub orphaned recommendations");
                SessionError::Internal("failed to scrub orphaned recommendations")
            })?;
        Ok(recommendation_store)
    }

    fn rebind_live_sessions(
        &self,
        workspace: &WorkspaceState,
    ) -> std::collections::HashSet<String> {
        let reader = workspace.metadata.session_reader();
        self.state
            .sessions
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|(id, handle)| {
                handle.runtime.rebind_output_recency_store(&reader);
                handle.info.has_live_runtime().then(|| id.clone())
            })
            .collect()
    }

    fn reconcile_adopted_workspace_orphans(
        &self,
        workspace: &WorkspaceState,
        live_ids: &std::collections::HashSet<String>,
    ) -> Result<(), SessionError> {
        let now = iso_now();
        for session in workspace
            .metadata
            .read_all_sessions()
            .map_err(session_records_unavailable)?
        {
            if metadata::is_orphan_candidate(&session.status) && !live_ids.contains(&session.id) {
                let _ = workspace.metadata.mutate_session_optional(
                    &session.id,
                    WriteScope::ATTENTION,
                    |current| {
                        if !metadata::is_orphan_candidate(&current.status) {
                            return Ok(false);
                        }
                        *current = metadata::reconcile_orphaned_session(current.clone(), &now);
                        Ok(true)
                    },
                );
            }
        }
        let protected_deliveries =
            recommendation_deliveries_in_flight_for_workspace(&workspace.path);
        workspace
            .recommendation_store
            .recover_orphaned_executions(live_ids, &protected_deliveries, now)
            .map(|_| ())
            .map_err(|_| {
                tracing::warn!("failed to recover orphaned recommendation executions");
                SessionError::Internal("failed to recover orphaned recommendation executions")
            })
    }

    fn recover_workspace_taskmaster(
        &self,
        path: &Path,
        global_dir: &Path,
        sql: Option<&crate::taskmaster::store::RecommendationStore>,
    ) {
        let runtime = crate::taskmaster::assessment_access::runtime_for(&self.state);
        let reconciliation = runtime.with_workspace_settings(path, |settings| {
            use crate::taskmaster::assessment_access::{reconcile_metadata, reconcile_store};
            match sql {
                Some(store) => reconcile_store(store, settings),
                None => reconcile_metadata(global_dir, settings),
            }
        });
        if !matches!(reconciliation, Ok(Ok(()))) {
            tracing::warn!(
                "Assessment access reconciliation is unavailable; assessment consumers remain fenced"
            );
        }
    }

    fn recover_workspace_image_context(&self) {
        let workspace = self.state.workspace.lock().unwrap();
        let Some(ws) = workspace.as_ref() else {
            return;
        };
        let recover = || {
            let root = ws.metadata.root_path();
            #[cfg(all(windows, target_arch = "x86_64"))]
            let _namespace =
                crate::workspace_runtime::pin_metadata_root(&root, ws.lease.as_deref())?;
            crate::image_context::recover(&root, &ws.metadata)
        };
        if recover().is_err() {
            tracing::warn!("Image context recovery deferred");
        }
    }

    pub(crate) async fn create_session(
        &self,
        request: CreateSessionCommand,
    ) -> Result<SessionInfo, SessionError> {
        let creation = create_session_workflow(self.state.clone(), request, git::detect);
        if self.sql_writes().is_none() {
            return creation.await;
        }
        // The session waits for its first save. A caller that gives up meanwhile
        // must not leave a session that never starts.
        tokio::spawn(creation)
            .await
            .unwrap_or(Err(SessionError::Internal("application operation failed")))
    }

    pub(crate) async fn resume_session(
        &self,
        id: &str,
        requested_strategy: Option<harness::ResumeStrategy>,
        terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
    ) -> Result<SessionInfo, SessionError> {
        if self.sql_writes().is_none() {
            return resume_session_workflow(
                self.state.clone(),
                id,
                requested_strategy,
                terminal_color,
            )
            .await;
        }
        let (state, id) = (self.state.clone(), id.to_owned());
        tokio::spawn(async move {
            resume_session_workflow(state, &id, requested_strategy, terminal_color).await
        })
        .await
        .unwrap_or(Err(SessionError::Internal("application operation failed")))
    }

    #[cfg(test)]
    pub(crate) fn report_harness_session(
        &self,
        id: &str,
        report: metadata::HarnessSessionReport,
    ) -> Result<metadata::HarnessSessionMergeResult, SessionError> {
        self.report_harness_session_with_codex_context(id, report, None, None, false)
    }

    pub(crate) fn report_harness_session_with_codex_context(
        &self,
        id: &str,
        report: metadata::HarnessSessionReport,
        session_start_source: Option<&str>,
        session_start_event: Option<&str>,
        report_authenticated: bool,
    ) -> Result<metadata::HarnessSessionMergeResult, SessionError> {
        self.report_harness_session_with_completion(
            id,
            report,
            session_start_source,
            session_start_event,
            report_authenticated,
            None,
        )
        .map(|completion| completion.result)
    }

    pub(crate) fn report_harness_session_with_completion(
        &self,
        id: &str,
        report: metadata::HarnessSessionReport,
        session_start_source: Option<&str>,
        session_start_event: Option<&str>,
        report_authenticated: bool,
        report_token: Option<&str>,
    ) -> Result<identity_completion::Completion, SessionError> {
        if !metadata::valid_harness_session_report_context(
            &report,
            session_start_source,
            session_start_event,
        ) {
            return Ok(identity_completion::Completion::new(
                metadata::HarnessSessionMerge::status(metadata::HarnessSessionMergeResult::Invalid),
                None,
            ));
        }
        let now = iso_now();
        let workspace = self.state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
        let context = identity_completion::Context::capture(
            &self.state,
            workspace,
            id,
            report_authenticated,
            report_token,
        );
        let allow_codex_identity_replacement = report_authenticated
            && session_start_source == Some("clear")
            && session_start_event == Some("SessionStart")
            && workspace
                .metadata
                .read_session(id)
                .filter(|meta| meta.harness == "codex")
                .and_then(|meta| meta.resume.and_then(|resume| resume.harness_session_id))
                .is_some_and(|previous| {
                    crate::codex_session_store::native_identity_reset_is_authorized(id, &previous)
                });
        let merged = workspace.metadata.merge_harness_session_identity(
            id,
            &report,
            &now,
            allow_codex_identity_replacement,
        );
        let completion = identity_completion::Completion::new(merged, Some(context));
        #[cfg(test)]
        identity_completion::testing::before_publication(&workspace.metadata.root_path());
        completion.publish(&self.state, workspace, id);
        Ok(completion)
    }

    /// Applies one normalized attention signal while holding the workspace
    /// and sessions locks in that order. The metadata merge, stale hook
    /// rejection, lifecycle check, live projection, and hook-only runtime
    /// bookkeeping are one critical section so the durable and live stores
    /// cannot observe different winners.
    pub(crate) fn apply_attention_signal(
        &self,
        signal: AttentionMergeSignal,
    ) -> Result<metadata::AttentionMergeResult, SessionError> {
        if let Some(writes) = self.sql_writes() {
            return self.apply_attention_signal_sql(writes, signal);
        }
        // Serialize plan-reference writes with projection admission. Ordinary
        // attention reports keep the existing workspace/session lock path.
        let _projection = (signal.plan_path != metadata::PlanPathUpdate::Unchanged).then(|| {
            self.state
                .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication)
        });
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        let mut sessions = self.state.sessions.lock().unwrap();
        let session = sessions.get_mut(&signal.session_id);
        let accepted_input_at = session
            .as_ref()
            .and_then(|handle| handle.runtime.accepted_input_at);
        if let Some(stop) =
            admit_attention_signal(session, &signal, accepted_input_at, true, |handle| {
                require_alive_session(workspace, handle, &signal)
            })?
        {
            return Ok(stop);
        }
        let (result, plan_changed) = workspace.metadata.merge_agent_attention_with_plan_effect(
            &signal.session_id,
            &signal.observed_status,
            signal.message.as_deref(),
            &signal.plan_path,
            &signal.timestamp,
            signal.merge_source(),
            signal.confidence,
            signal.activate_work_hook,
        );
        if result == metadata::AttentionMergeResult::Accepted {
            if let Some(handle) = sessions.get_mut(&signal.session_id) {
                let stored = workspace.metadata.read_session(&signal.session_id);
                bind_accepted_attention(handle, stored.as_ref(), &signal);
            }
            if plan_changed {
                self.state.updates.session_inputs_changed();
            }
        }
        Ok(result)
    }

    pub(crate) async fn apply_debug_attention(
        &self,
        id: &str,
        signal: DebugAttentionSignal,
    ) -> Result<metadata::AttentionMergeResult, SessionError> {
        if !matches!(
            signal.attention.as_str(),
            "working" | "idle" | "needs_you" | "blocked" | "failed" | "capped"
        ) {
            return Err(SessionError::EmptyBadRequest);
        }

        let observed_status = if signal.attention == "needs_you" {
            "waiting_for_input".to_string()
        } else {
            signal.attention.clone()
        };
        let is_capped = signal.attention == "capped";
        let summary_message = if is_capped {
            None
        } else {
            signal.message.clone()
        };
        let debug_hint_mutation = if is_capped {
            signal
                .message
                .map(DebugHintMutation::Set)
                .unwrap_or(DebugHintMutation::Preserve)
        } else {
            DebugHintMutation::Clear
        };
        let application = SessionApplication::new(self.state.clone());
        let id = id.to_string();
        tokio::task::spawn_blocking(move || {
            let result = application.apply_attention_signal(AttentionMergeSignal {
                session_id: id.clone(),
                observed_status,
                message: summary_message,
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: iso_now(),
                source: "debug".into(),
                confidence: 0.0,
                observed_at: None,
                hook_receipt_sequence: None,
                reject_stale_observed_at: false,
                update_hook_timestamp: false,
                clear_pending_work_signal: false,
                require_alive: true,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: Some(debug_hint_mutation),
            })?;
            Ok(result)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "debug attention metadata task failed");
            SessionError::Internal("application operation failed")
        })?
    }

    pub(crate) fn report_plan_path(
        &self,
        id: &str,
        reported_path: &str,
    ) -> Result<(), SessionError> {
        if let Some(writes) = self.sql_writes() {
            return self.report_plan_path_sql(writes, id, reported_path);
        }
        let (expected_store, expected_meta, legacy_root) = {
            let workspace = self.state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
            (
                workspace.metadata.branch_documents.clone(),
                workspace
                    .metadata
                    .read_session(id)
                    .ok_or(SessionError::NotFound)?,
                workspace.path.clone(),
            )
        };
        let follow = || {
            let subject = crate::session_location::subject(&self.state, id);
            Ok(subject.map(|(root, _)| root).ok())
        };
        let report_root = plan_paths::report_root(&expected_meta, follow, legacy_root)?;
        let branch = crate::branch_documents::identity(&report_root).ok();
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        if !Arc::ptr_eq(&expected_store, &workspace.metadata.branch_documents)
            || crate::branch_documents::identity(&report_root).ok() != branch
        {
            return Err(SessionError::Conflict);
        }
        let result = workspace
            .metadata
            .mutate_session_optional(id, WriteScope::NONE, |metadata| {
                if metadata.cwd != expected_meta.cwd
                    || metadata.worktree_binding != expected_meta.worktree_binding
                {
                    return Err(std::io::Error::other("session location changed"));
                }
                match plan_paths::reported_plan(metadata, &report_root, reported_path)? {
                    PlanChange::Set(reference) => {
                        metadata.plan_path = Some(reference);
                        Ok(true)
                    }
                    PlanChange::DocumentOnly(reference) => {
                        crate::branch_documents::publish(
                            &workspace.metadata.branch_documents,
                            &reference,
                        )
                        .map_err(std::io::Error::other)?;
                        Ok(false)
                    }
                    PlanChange::Keep => Ok(false),
                }
            })
            .map_err(metadata_transaction_error)?;
        let Some(record) = result else {
            return Ok(());
        };
        let metadata = record.metadata;
        plan_paths::publish_saved_plan(&workspace.metadata.branch_documents, &metadata)?;
        let event = plan_paths::reported_event(&metadata);
        workspace.metadata.append_event(id, &event);
        Ok(())
    }

    /// Whether the session's own plan changed. A SQL workspace answers `false`
    /// and saves it afterwards.
    pub(crate) fn persist_printed_plan_fallback(
        &self,
        session_id: &str,
        printed_path: &str,
    ) -> bool {
        let home_dir = dirs::home_dir();
        self.persist_printed_plan_fallback_with_home(session_id, printed_path, home_dir.as_deref())
    }

    pub(crate) fn persist_printed_plan_fallback_with_home(
        &self,
        session_id: &str,
        printed_path: &str,
        home_dir: Option<&Path>,
    ) -> bool {
        if let Some(writes) = self.sql_writes() {
            self.persist_printed_plan_fallback_sql(writes, session_id, printed_path, home_dir);
            return false;
        }
        let (expected_store, expected_meta) = {
            let workspace = self.state.workspace.lock().unwrap();
            let Some(workspace) = workspace.as_ref() else {
                return false;
            };
            let Some(meta) = workspace.metadata.read_session(session_id) else {
                return false;
            };
            (workspace.metadata.branch_documents.clone(), meta)
        };
        let Ok(location) = PlanLocation::capture(&self.state, &expected_meta) else {
            return false;
        };
        let workspace_guard = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace_guard.as_ref() else {
            return false;
        };
        if !Arc::ptr_eq(&expected_store, &workspace.metadata.branch_documents) {
            return false;
        }
        matches!(
            workspace
                .metadata
                .mutate_session_optional(session_id, WriteScope::NONE, |metadata| {
                    if workspace
                        .metadata
                        .plan_path_is_explicitly_cleared(session_id)
                    {
                        return Ok(false);
                    }
                    if metadata.cwd != expected_meta.cwd
                        || metadata.worktree_binding != expected_meta.worktree_binding
                        || !location.matches(&self.state, metadata)
                    {
                        return Ok(false);
                    }
                    let document = plan_paths::printed_document(
                        metadata.worktree_binding.is_some(),
                        &location.directory,
                        printed_path,
                        home_dir,
                    );
                    if !location.matches(&self.state, metadata) {
                        return Ok(false);
                    }
                    let Some(reference) = document else {
                        return Ok(false);
                    };
                    let set = metadata.plan_path.is_none();
                    crate::branch_documents::publish(
                        &workspace.metadata.branch_documents,
                        &reference,
                    )
                    .map_err(std::io::Error::other)?;
                    if set {
                        metadata.plan_path = Some(reference);
                    }
                    Ok(set)
                }),
            Ok(Some(_))
        )
    }

    /// Apply best-effort UI status only to this live, admitted runtime. Terminal
    /// evidence can replace its hooks, never separate user/agent attention.
    #[cfg(test)]
    pub(crate) fn apply_terminal_status(
        &self,
        id: &str,
        generation: u64,
        status: crate::runtime::terminal_status::Status,
    ) -> bool {
        self.apply_terminal_status_for_output(id, generation, status)
            .0
    }

    pub(crate) fn apply_terminal_status_for_output(
        &self,
        id: &str,
        generation: u64,
        status: crate::runtime::terminal_status::Status,
    ) -> (bool, bool) {
        use crate::runtime::terminal_status::Status;
        if let Some(writes) = self.sql_writes() {
            return self.apply_terminal_status_sql(writes, id, generation, status);
        }
        let workspace = self.state.workspace.lock().unwrap();
        let Some(workspace) = workspace.as_ref() else {
            return (false, false);
        };
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions.get_mut(id) else {
            return (false, false);
        };
        let Some(profile) = handle.runtime.terminal_status_profile else {
            return (false, false);
        };
        if handle.runtime.run_generation() != generation
            || !sql_runtime::accepts_terminal_status(handle, profile)
        {
            return (false, false);
        }
        if status == Status::Unknown && !handle.runtime.terminal_status_active {
            return (false, false);
        }
        let codex_done = status == Status::CodexDone
            && profile == crate::runtime::terminal_status::Profile::Codex
            && handle.runtime.terminal_status_active
            && handle.info.attention_origin() == Some(profile.origin())
            && handle.info.observed_status.as_deref() == Some("working");
        handle.runtime.terminal_status_active = true;
        if !sql_runtime::shows_replaceable_status(handle, profile, status) {
            return (false, false);
        }
        let result = workspace
            .metadata
            .apply_attention(id, || AttentionMutation::TerminalStatus {
                observed: status.observed_status(),
                origin: profile.origin(),
            });
        let stored = match result {
            Ok((Some(record), _)) => record.metadata,
            Ok((None, _)) => return (false, false),
            Err(error) => {
                tracing::warn!(session_id = id, %error, "could not persist native terminal status");
                return (false, false);
            }
        };
        crate::runtime::observed_status::mirror_committed_attention(
            handle,
            &stored,
            crate::runtime::observed_status::AttentionMirrorOptions::native_terminal_status(
                status.attention_reason(),
            ),
        );
        // Preserve the existing attention authority and idle projection. Only
        // Next Prompt needs to distinguish completion from a startup idle.
        handle.runtime.next_prompt.codex_done = if codex_done {
            stored
                .provenance
                .attention_updated_at
                .clone()
                .map(|stamp| (generation, stamp))
        } else {
            None
        };
        let rearmed = sql_runtime::recheck_capacity(handle, profile, status);
        self.state.updates.output_changed();
        (true, rearmed)
    }

    /// Commits a runtime-observed process transition before publishing its live
    /// attention mirror. A generation fence rejects output from a replaced run.
    pub(crate) fn persist_process_transition(
        &self,
        session_id: &str,
        expected_generation: Option<u64>,
        transition: crate::runtime::observed_status::ProcessTransition,
    ) -> bool {
        if let Some(writes) = self.sql_writes() {
            // The idle timeout has its own writer.
            return matches!(
                transition,
                crate::runtime::observed_status::ProcessTransition::CommittedWorking
            ) && self.commit_working_sql(writes, session_id, expected_generation);
        }
        let workspace_guard = self.state.workspace.lock().unwrap();
        let mut sessions = self.state.sessions.lock().unwrap();
        if expected_generation.is_some_and(|generation| {
            !sessions.get(session_id).is_some_and(|handle| {
                handle.runtime.run_generation() == generation
                    && sql_runtime::may_commit_working(handle)
            })
        }) {
            return false;
        }
        let fields = crate::runtime::observed_status::process_transition_fields(transition);
        let committed = match workspace_guard.as_ref() {
            Some(workspace) => {
                let Ok(Some(record)) = workspace.metadata.mutate_session_optional(
                    session_id,
                    WriteScope::ATTENTION,
                    |metadata| {
                        if !metadata::source_priority::can_overwrite(
                            "process",
                            metadata.attention_source(),
                            metadata.attention_age_secs(),
                        ) {
                            return Ok(false);
                        }
                        crate::runtime::observed_status::apply_process_transition_to_meta(
                            metadata, &fields,
                        );
                        Ok(true)
                    },
                ) else {
                    return false;
                };
                Some(record.metadata)
            }
            None if expected_generation.is_some() => None,
            None => return false,
        };
        let Some(handle) = sessions.get_mut(session_id) else {
            return true;
        };
        sql_runtime::publish_process_transition(handle, &fields, committed.as_ref());
        true
    }

    /// Reads the store in a SQL workspace, so only for a blocking thread.
    pub(crate) fn read_plan_content(&self, id: &str) -> Result<String, SessionError> {
        let saved = SavedRecord::read(&self.state, id)?;
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        let metadata = record_in(workspace, saved.as_ref(), id).ok_or(SessionError::NotFound)?;
        let bound_root = metadata
            .worktree_binding
            .as_ref()
            .map(|binding| binding.validate())
            .transpose()
            .map_err(|_| SessionError::Conflict)?;
        let plan_path = metadata.plan_path.ok_or(SessionError::Conflict)?;
        resolve_openable_plan_reference(&workspace.path, &plan_path)
            .map_err(|_| SessionError::Conflict)?;
        let root = plan_path
            .worktree_root
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| workspace.path.clone())
            .canonicalize()
            .map_err(|_| SessionError::Conflict)?;
        if bound_root.is_some_and(|bound| bound != root) {
            return Err(SessionError::Conflict);
        }
        crate::branch_documents::read_markdown(&root, &plan_path.relative_path)
            .map_err(|_| SessionError::Conflict)
    }

    pub(crate) async fn request_plan_review_to_runtime(
        &self,
        id: &str,
        identity: &crate::runtime::session_runtime::RuntimeIdentity,
        control_tx: &tokio::sync::mpsc::Sender<crate::runtime::session_runtime::RuntimeCommand>,
    ) -> Result<(), SessionError> {
        let held = SavedRecord::hold(&self.state, id).await?;
        let (plan_path, reference, store) = {
            let workspace_guard = self.state.workspace.lock().unwrap();
            let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
            let metadata = record_in(workspace, held.as_ref(), id).ok_or(SessionError::NotFound)?;
            let bound_root = metadata
                .worktree_binding
                .as_ref()
                .map(|binding| binding.validate())
                .transpose()
                .map_err(|_| SessionError::Conflict)?;
            if metadata.lifecycle != "alive" {
                return Err(SessionError::Conflict);
            }
            let path = metadata.plan_path.ok_or(SessionError::Conflict)?;
            let resolved = resolve_openable_plan_reference(&workspace.path, &path)
                .map_err(|_| SessionError::Conflict)?;
            let launch_root = std::path::Path::new(&metadata.cwd).canonicalize().ok();
            let selected_root = path
                .worktree_root
                .as_deref()
                .and_then(|root| std::path::Path::new(root).canonicalize().ok());
            let document_root = selected_root
                .clone()
                .or_else(|| workspace.path.canonicalize().ok())
                .ok_or(SessionError::Conflict)?;
            if bound_root.is_some_and(|bound| bound != document_root) {
                return Err(SessionError::Conflict);
            }
            let prompt_path = if selected_root.is_some() && selected_root != launch_root {
                resolved.to_string_lossy().into_owned()
            } else {
                path.relative_path.clone()
            };
            (
                prompt_path,
                path,
                workspace.metadata.branch_documents.clone(),
            )
        };
        let prompt = format!(
            "Please review the plan or specification at {plan_path}. Delegate this review to a subagent if you can; otherwise review it yourself. Check for missing requirements, risky assumptions, and unclear steps, then report the findings.\r"
        );
        let state = self.state.clone();
        let target = id.to_owned();
        let captured_store = store.clone();
        let held = Lent::new(held);
        crate::runtime::terminal_runtime::submit_approved_input_to_runtime_with_admission(
            &self.state,
            id,
            identity,
            control_tx,
            prompt,
            move |send| {
                let held = held.take()?;
                let workspace = state.workspace.lock().map_err(|_| ())?;
                let ws = workspace.as_ref().ok_or(())?;
                if !Arc::ptr_eq(&captured_store, &ws.metadata.branch_documents) {
                    return Err(());
                }
                let meta = record_in(ws, held.as_ref(), &target).ok_or(())?;
                if meta.lifecycle != "alive" || meta.plan_path.as_ref() != Some(&reference) {
                    return Err(());
                }
                let bound_root = meta
                    .worktree_binding
                    .as_ref()
                    .map(|binding| binding.validate())
                    .transpose()
                    .map_err(|_| ())?;
                resolve_openable_plan_reference(&ws.path, &reference).map_err(|_| ())?;
                let root = reference
                    .worktree_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| ws.path.clone())
                    .canonicalize()
                    .map_err(|_| ())?;
                if bound_root.is_some_and(|bound| bound != root) {
                    return Err(());
                }
                crate::branch_documents::read_markdown(&root, &reference.relative_path)
                    .map_err(|_| ())?;
                send()
            },
        )
        .await
        .map_err(|_| SessionError::Conflict)?;
        if let Some(workspace) = self.state.workspace.lock().unwrap().as_ref() {
            if !Arc::ptr_eq(&store, &workspace.metadata.branch_documents) {
                return Ok(());
            }
            workspace.metadata.append_event(
                id,
                &metadata::Event {
                    event_type: "plan_review_requested".into(),
                    timestamp: iso_now(),
                    status: "working".into(),
                    observed_status: Some("working".into()),
                    confidence: None,
                    summary: Some("User requested plan review.".into()),
                    source: Some("user".into()),
                    recommendation_id: None,
                },
            );
        }
        Ok(())
    }

    pub(crate) async fn report_attention(
        &self,
        id: &str,
        signal: AttentionSignal,
    ) -> Result<(), SessionError> {
        // Receipt bookkeeping shares a contended synchronous authority fence.
        // Wait for it off the Tokio worker just like the metadata merge below.
        let receipt_app = Self::new(self.state.clone());
        let receipt_id = id.to_string();
        let (receipt, signal) = tokio::task::spawn_blocking(move || {
            let receipt = prompt_protected_receipt(&receipt_app, &receipt_id, &signal)?;
            Ok::<_, SessionError>((receipt, signal))
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "attention receipt task failed");
            SessionError::Internal("application operation failed")
        })??;
        let (protected_prompt_harness, hook_receipt_sequence) = match receipt {
            PromptReceipt::Completed(result) => return result,
            PromptReceipt::Continue {
                protected,
                hook_receipt_sequence,
            } => (protected, hook_receipt_sequence),
        };
        if protected_prompt_harness {
            return Err(SessionError::EmptyBadRequest);
        }
        let opencode_authority = opencode_report_authority(self, id, &signal)?;
        let codex_hook = self.validate_codex_hook_signal(id, &signal)?;
        let observed_at = signal
            .observed_at
            .as_deref()
            .map(parse_hook_observed_at)
            .transpose()
            .map_err(|_| SessionError::EmptyBadRequest)?;
        let active_alias = matches!(signal.status.as_str(), "thinking" | "reasoning");
        if !active_alias && !peon::is_valid_observed_status(&signal.status) {
            return Err(SessionError::EmptyBadRequest);
        }
        let supports_active_work = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|handle| handle.active_work_hook)
            || codex_hook
            || opencode_hook_by_source(&signal.source);
        let status = normalize_hook_attention_status(&signal.status, supports_active_work)
            .ok_or(SessionError::EmptyBadRequest)?;
        if observed_at.is_some_and(|timestamp| {
            self.state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .and_then(|handle| handle.runtime.accepted_input_at)
                .is_some_and(|accepted_at| timestamp <= accepted_at)
        }) {
            return self
                .workspace_exists()
                .then_some(())
                .ok_or(SessionError::Conflict);
        }
        let cwd = signal.cwd.filter(|cwd| !cwd.is_empty());
        let state = self.state.clone();
        let id = id.to_string();
        let merge_id = id.clone();
        let merge_status = status.clone();
        let message = signal.message;
        let plan_path = signal.plan_path;
        let merge_source = if codex_hook {
            "codex_hook".to_string()
        } else {
            "agent".to_string()
        };
        let result = tokio::task::spawn_blocking(move || {
            SessionApplication::new(state).apply_attention_signal(AttentionMergeSignal {
                session_id: merge_id,
                observed_status: merge_status,
                message,
                plan_path,
                timestamp: iso_now(),
                source: merge_source,
                confidence: 1.0,
                observed_at,
                hook_receipt_sequence,
                reject_stale_observed_at: true,
                update_hook_timestamp: true,
                clear_pending_work_signal: true,
                require_alive: codex_hook || opencode_authority.is_some(),
                activate_work_hook: codex_hook || opencode_authority.is_some(),
                opencode_authority,
                debug_hint_mutation: None,
            })
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "attention metadata task failed");
            SessionError::Internal("application operation failed")
        })??;
        match result {
            metadata::AttentionMergeResult::Accepted => {
                if let ("working", Some(observed_at)) = (status.as_str(), observed_at) {
                    clear_claude_capacity_after_working(&self.state, &id, observed_at);
                }
                note_accepted_attention_buffers(&self.state, &id, cwd);
                Ok(())
            }
            metadata::AttentionMergeResult::Ignored => Ok(()),
            metadata::AttentionMergeResult::NotFound => Err(SessionError::NotFound),
            metadata::AttentionMergeResult::PersistFailed => {
                Err(SessionError::Internal("application operation failed"))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn report_prompt_attention(
        &self,
        request: PromptAttentionRequest<'_>,
    ) -> Result<(), SessionError> {
        self.report_prompt_attention_with_effect(request, None).0
    }

    pub(crate) fn report_prompt_attention_with_effect(
        &self,
        request: PromptAttentionRequest<'_>,
        claude_prompt: Option<crate::runtime::prompt_authority::ClaudePrompt>,
    ) -> (Result<(), SessionError>, bool) {
        let mut write_attempted = false;
        let result = self.apply_prompt_attention(request, claude_prompt, &mut write_attempted);
        (result, write_attempted)
    }

    fn apply_prompt_attention(
        &self,
        request: PromptAttentionRequest<'_>,
        claude_prompt: Option<crate::runtime::prompt_authority::ClaudePrompt>,
        write_attempted: &mut bool,
    ) -> Result<(), SessionError> {
        let ValidatedPromptAttention {
            harness_id,
            action,
            generation,
            observed_at,
        } = validate_prompt_attention_request(&request)?;
        let PromptAttentionRequest {
            id,
            notification_type,
            native_session_id,
            cwd,
            ..
        } = request;
        let report = PromptReport {
            claude_prompt,
            id: id.into(),
            harness_id,
            action,
            generation: generation.into(),
            native_session_id: native_session_id.into(),
            notification_type: notification_type.map(str::to_owned),
            observed_at,
            cwd: cwd.map(str::to_owned),
        };
        if let Some(writes) = self.sql_writes() {
            return self.apply_prompt_attention_sql(writes, report, write_attempted);
        }

        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace = self.state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
        let metadata = workspace
            .metadata
            .read_session(id)
            .filter(|metadata| metadata.harness == harness_id && metadata.lifecycle == "alive")
            .ok_or(SessionError::EmptyBadRequest)?;
        let native_id = metadata
            .resume
            .as_ref()
            .and_then(|resume| resume.harness_session_id.as_deref());
        let mut sessions = self.state.sessions.lock().unwrap();
        let handle = sessions
            .get_mut(id)
            .filter(|handle| handle_is_active_for_harness(handle, harness_id))
            .ok_or(SessionError::EmptyBadRequest)?;
        let receipt = report.receive(handle)?;
        let Some((next_kind, status)) = report.admit(handle, native_id, receipt)? else {
            return Ok(());
        };
        // A failure from here can follow a durable write even if the live
        // authority or projection was not updated.
        *write_attempted = true;
        let committed = merge_prompt_record(&workspace.metadata, id, status)?;
        report.publish(
            &self.state,
            handle,
            committed.as_ref().map(|committed| &committed.metadata),
            next_kind,
            receipt.sequence,
        )
    }

    fn validate_codex_hook_signal(
        &self,
        id: &str,
        signal: &AttentionSignal,
    ) -> Result<bool, SessionError> {
        let Some(source) = signal.source.as_deref() else {
            return Ok(false);
        };
        if token_hook_harness(Some(source)).is_some() {
            return Ok(false);
        }
        if source != "codex_hook" {
            return Err(SessionError::EmptyBadRequest);
        }
        let event = signal
            .event
            .as_deref()
            .ok_or(SessionError::EmptyBadRequest)?;
        let expected_status = match event {
            "UserPromptSubmit" => "working",
            "PermissionRequest" => "waiting_for_input",
            "Stop" => "idle",
            "SessionStart" => return Err(SessionError::EmptyBadRequest),
            _ => return Err(SessionError::EmptyBadRequest),
        };
        if signal.status != expected_status || signal.observed_at.is_none() {
            return Err(SessionError::EmptyBadRequest);
        }
        let fingerprint = signal
            .hook_fingerprint
            .as_deref()
            .filter(|fingerprint| metadata::valid_hook_fingerprint(fingerprint))
            .ok_or(SessionError::EmptyBadRequest)?;
        let reporter_path = |home: &Path| {
            home.join(".orkworks/hook-scripts")
                .join(crate::harness::integrations::ReporterPlatform::current().asset_name())
        };
        let native_fingerprint = || {
            dirs::home_dir()
                .map(|home| reporter_path(&home))
                .and_then(|reporter| {
                    crate::harness::integrations::current_codex_hook_fingerprint(&reporter).ok()
                })
        };
        #[cfg(test)]
        let expected_fingerprint =
            self.fixture_codex_reporter_home
                .as_deref()
                .map_or_else(native_fingerprint, |home| {
                    crate::harness::integrations::fixture_codex_hook_fingerprint(
                        home,
                        &reporter_path(home),
                    )
                    .ok()
                });
        #[cfg(not(test))]
        let expected_fingerprint = native_fingerprint();
        let expected_fingerprint = expected_fingerprint.ok_or(SessionError::EmptyBadRequest)?;
        if fingerprint != expected_fingerprint {
            return Err(SessionError::EmptyBadRequest);
        }
        let is_codex = self
            .harness_identity(id)
            .is_some_and(|(harness, _)| harness == "codex");
        if !is_codex {
            return Err(SessionError::EmptyBadRequest);
        }
        Ok(true)
    }

    fn workspace_exists(&self) -> bool {
        self.state.workspace.lock().unwrap().is_some()
    }

    pub(crate) async fn select_plan(
        &self,
        id: &str,
        selection: PlanSelection,
    ) -> Result<PlanSelectionResult, SessionError> {
        let PlanSelection { printed_path } = selection;
        let state = self.state.clone();
        let id = id.to_string();
        tokio::task::spawn_blocking(move || {
            let home = dirs::home_dir();
            Self::select_plan_blocking(state, id, printed_path, home)
        })
        .await
        .map_err(|_| SessionError::Internal("application operation failed"))?
    }

    #[cfg(test)]
    pub(crate) async fn select_plan_with_home(
        &self,
        id: &str,
        selection: PlanSelection,
        home: Option<PathBuf>,
    ) -> Result<PlanSelectionResult, SessionError> {
        let PlanSelection { printed_path } = selection;
        let state = self.state.clone();
        let id = id.to_string();
        tokio::task::spawn_blocking(move || {
            Self::select_plan_blocking(state, id, printed_path, home)
        })
        .await
        .map_err(|_| SessionError::Internal("application operation failed"))?
    }

    fn select_plan_blocking(
        state: Arc<AppState>,
        id: String,
        printed_path: String,
        home: Option<PathBuf>,
    ) -> Result<PlanSelectionResult, SessionError> {
        let application = Self::new(state.clone());
        if let Some(writes) = application.sql_writes() {
            return application.select_plan_sql(writes, &id, printed_path, home);
        }
        let (expected_store, expected_meta) = {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
            (
                workspace.metadata.branch_documents.clone(),
                workspace
                    .metadata
                    .read_session(&id)
                    .ok_or(SessionError::NotFound)?,
            )
        };
        let location =
            PlanLocation::capture(&state, &expected_meta).map_err(|_| SessionError::Conflict)?;
        let workspace = state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
        if !Arc::ptr_eq(&expected_store, &workspace.metadata.branch_documents) {
            return Err(SessionError::Conflict);
        }
        let record = workspace
            .metadata
            .mutate_session(&id, WriteScope::NONE, |meta| {
                if meta.cwd != expected_meta.cwd
                    || meta.worktree_binding != expected_meta.worktree_binding
                    || !location.matches(&state, meta)
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "session location changed",
                    ));
                }
                let reference = plan_paths::selected_plan(
                    meta,
                    &location.directory,
                    &printed_path,
                    home.as_deref(),
                )?;
                if !location.matches(&state, meta) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "session location changed",
                    ));
                }
                meta.plan_path = Some(reference);
                Ok(())
            })
            .map_err(metadata_transaction_error)?;
        let documents = &workspace.metadata.branch_documents;
        let selected = plan_paths::publish_selected_plan(documents, &record.metadata)?;
        let event = plan_paths::selected_event(&record.metadata);
        workspace.metadata.append_event(&id, &event);
        Ok(selected)
    }

    pub(crate) fn set_active_session(&self, session_id: &str) -> Result<(), SessionError> {
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        let edit = workspace
            .metadata
            .edit_workspace_memory()
            .map_err(workspace_memory_error)?;
        let existing = edit.read().map_err(workspace_memory_error)?;
        edit.write(&metadata::WorkspaceMemory {
            last_active_session_id: Some(session_id.to_string()),
            last_active_at: Some(iso_now()),
            active_harness_ids: existing
                .as_ref()
                .map(|memory| memory.active_harness_ids.clone())
                .unwrap_or_default(),
            active_harness_revision: existing
                .as_ref()
                .map_or(0, |memory| memory.active_harness_revision),
        })
        .map_err(workspace_memory_error)?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_active_harnesses(
        &self,
        active_harness_ids: Vec<String>,
    ) -> Result<(), SessionError> {
        let expected_active_harness_revision = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .ok_or(SessionError::Conflict)?
            .metadata
            .read_workspace_memory()
            .unwrap_or_default()
            .active_harness_revision;
        self.set_active_harnesses_at(active_harness_ids, expected_active_harness_revision)
            .map(|_| ())
    }

    fn resolve_active_harness_ids(
        registry: &harness::registry::ResolvedHarnessRegistry,
        active_harness_ids: &[String],
    ) -> Result<Vec<String>, SessionError> {
        let mut resolved = Vec::with_capacity(active_harness_ids.len());
        for id in active_harness_ids {
            match registry.get(id) {
                Some(harness) if harness.definition.retired => {
                    return Err(SessionError::BadRequest(
                        "The selected coding tool is retired and cannot be enabled.",
                    ));
                }
                Some(harness) => resolved.push(harness.definition.id.clone()),
                None => {
                    return Err(SessionError::BadRequest(
                        "The selected coding tool is no longer available.",
                    ));
                }
            }
        }
        Ok(resolved)
    }

    fn revoke_disabled_prompt_harnesses_locked(
        &self,
        workspace: &WorkspaceState,
        disabled_prompt_harnesses: &[&str],
        retry_ids: &mut Vec<String>,
    ) -> bool {
        if disabled_prompt_harnesses.is_empty() {
            return false;
        }
        let authority = crate::runtime::prompt_authority::registry();
        let mut sessions = self.state.sessions.lock().unwrap();
        let sql = sql_writes::SessionWrites::for_workspace(&self.state, workspace);
        let mut persistence_failed = false;
        for (session_id, handle) in sessions.iter_mut() {
            if !disabled_prompt_harnesses
                .iter()
                .any(|harness_id| Self::session_matches_harness(handle, harness_id))
            {
                continue;
            }
            let Some((_, generation)) = authority.generation_for_launch(session_id) else {
                continue;
            };
            if let Some(writes) = &sql {
                self.revoke_prompt_authority_sql(writes, session_id, &generation, handle);
                continue;
            }
            if Self::revoke_session_prompt_authority_locked(
                workspace,
                session_id,
                &generation,
                handle,
            ) {
                persistence_failed = true;
                retry_ids.push(session_id.clone());
            }
        }
        persistence_failed
    }

    fn apply_active_harnesses_at(
        &self,
        active_harness_ids: &[String],
        expected_active_harness_revision: u64,
        retry_ids: &mut Vec<String>,
    ) -> Result<metadata::WorkspaceMemory, SessionError> {
        let projection = self
            .state
            .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
        // Terminal-input effect callbacks hold `projection_lock` while they
        // update prompt authority. Keep this order consistent so harness
        // selection cannot hold the transition lock while waiting for input.
        let transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        let edit = workspace
            .metadata
            .edit_workspace_memory()
            .map_err(workspace_memory_error)?;
        let existing = edit
            .read()
            .map_err(workspace_memory_error)?
            .unwrap_or_default();
        if existing.active_harness_revision != expected_active_harness_revision {
            return Err(SessionError::Conflict);
        }
        let registry = self
            .state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned")
            .clone();
        let canonical_active_harness_ids =
            Self::resolve_active_harness_ids(&registry, active_harness_ids)?;
        let memory = metadata::WorkspaceMemory {
            last_active_session_id: existing.last_active_session_id,
            last_active_at: Some(iso_now()),
            active_harness_ids: canonical_active_harness_ids,
            active_harness_revision: existing.active_harness_revision.saturating_add(1),
        };
        let disabled_prompt_harnesses: Vec<&str> = existing
            .active_harness_ids
            .iter()
            .map(String::as_str)
            .filter(|id| {
                matches!(*id, "claude-code" | "copilot")
                    && !memory.active_harness_ids.iter().any(|active| active == id)
            })
            .collect();
        let revocation_persistence_failed = self.revoke_disabled_prompt_harnesses_locked(
            workspace,
            &disabled_prompt_harnesses,
            retry_ids,
        );
        let memory_result = edit.write(&memory).map_err(workspace_memory_error);
        drop(edit);
        drop(workspace_guard);
        drop(transition);
        drop(projection);
        memory_result?;
        if revocation_persistence_failed {
            return Err(SessionError::Internal("application operation failed"));
        }
        Ok(memory)
    }

    pub(crate) fn set_active_harnesses_at(
        &self,
        active_harness_ids: Vec<String>,
        expected_active_harness_revision: u64,
    ) -> Result<metadata::WorkspaceMemory, SessionError> {
        if active_harness_ids.len() > MAX_ACTIVE_HARNESS_IDS {
            return Err(SessionError::BadRequest(
                "Too many coding tools were selected.",
            ));
        }
        let mut retry_ids = Vec::new();
        let result = self.apply_active_harnesses_at(
            &active_harness_ids,
            expected_active_harness_revision,
            &mut retry_ids,
        );
        for session_id in retry_ids {
            self.schedule_prompt_tuple_clear_retry(&session_id);
        }
        result
    }

    pub(crate) async fn delete_session(&self, id: &str) -> Result<(), SessionError> {
        let (_reservation, generation) = {
            let _projection = self
                .state
                .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
            let (reservation, captured) = {
                let workspace = self.state.workspace.lock().unwrap();
                let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
                let reservation = ws
                    .metadata
                    .organization
                    .reserve(id)
                    .ok_or(SessionError::Conflict)?;
                let sessions = self.state.sessions.lock().unwrap();
                let handle = sessions.get(id).ok_or(SessionError::NotFound)?;
                (
                    reservation,
                    crate::runtime::session_runtime::CapturedRuntimeStop::capture(handle),
                )
            };
            captured.close();
            captured
                .signal(&self.state, id)
                .map_err(|_| SessionError::Conflict)?;
            (reservation, captured.identity.run_generation)
        };
        crate::runtime::terminal_runtime::set_session_status_for_generation(
            &self.state,
            id,
            generation,
            "killed",
        )
        .await;
        Ok(())
    }

    pub(crate) async fn forget_session(
        &self,
        id: &str,
    ) -> Result<session_actions::SessionActionOutcome, SessionError> {
        if let Some(writes) = self.sql_writes() {
            return Self::forget_session_sql(writes, id).await;
        }
        let _projection = self
            .state
            .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
        let workspace_guard = self.state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().ok_or(SessionError::Conflict)?;
        #[cfg(all(windows, target_arch = "x86_64"))]
        let _namespace = crate::workspace_runtime::CleanupNamespace::acquire(
            &workspace.metadata.root_path(),
            workspace.lease.as_deref(),
        )
        .map_err(|error| {
            tracing::warn!(%error, "Forget metadata binding failed");
            SessionError::ConflictWithMessage(
                "Session metadata unavailable; deletion was not performed",
            )
        })?;
        let _reservation = workspace
            .metadata
            .organization
            .reserve(id)
            .ok_or(SessionError::Conflict)?;
        {
            let sessions = self.state.sessions.lock().unwrap();
            if !session_actions::runtime_closed(
                sessions.get(id),
                self.state.session_pids.lock().unwrap().contains_key(id),
            ) {
                return Err(SessionError::ConflictWithMessage(
                    "Close must finish before deleting a session",
                ));
            }
            let record = workspace
                .metadata
                .try_read_revisioned_session(id)
                .map_err(|_| {
                    SessionError::ConflictWithMessage(
                        "Session metadata unavailable; deletion was not performed",
                    )
                })?
                .ok_or(SessionError::NotFound)?;
            if record.metadata.lifecycle_phase != "ended" || record.metadata.lifecycle != "dead" {
                return Err(SessionError::ConflictWithMessage(
                    "Close must finish before deleting a session",
                ));
            }
            workspace
                .metadata
                .organization
                .state(id, &record.metadata.created_at, true, false)
                .map_err(|_| SessionError::ConflictWithMessage("Session state unavailable"))?;
        }
        if !workspace
            .metadata
            .session_file_exists(id)
            .map_err(session_records_unavailable)?
        {
            return Err(SessionError::NotFound);
        }
        if let Err(error) =
            crate::runtime::retention::delete_session_evidence(workspace, id, |session_id| {
                workspace
                    .recommendation_store
                    .delete_referencing_session(session_id)
                    .map_err(|error| error.to_string())
            })
        {
            tracing::error!(session_id = %id, %error, "failed to delete session evidence");
            if error.record_removed {
                drop(workspace_guard);
                self.state.sessions.lock().unwrap().remove(id);
                self.clear_forgotten_session_tracking(id);
            }
            return Err(SessionError::CleanupIncomplete {
                record_removed: error.record_removed,
            });
        }
        drop(workspace_guard);

        self.state.sessions.lock().unwrap().remove(id);
        self.clear_forgotten_session_tracking(id);
        Ok(session_actions::SessionActionOutcome::Empty)
    }
}

fn workspace_path_matches(active_path: &Path, captured_path: Option<&Path>) -> bool {
    captured_path.is_some_and(|captured| captured == active_path)
}

impl PeonObservationOutputRange {
    fn key(&self, session_id: &str, candidate_index: usize) -> String {
        peon_observation_key(
            &self.runtime_instance_id,
            session_id,
            self.run_generation,
            self.first_revision,
            self.last_revision,
            candidate_index,
        )
    }
}

/// Peon's candidates whose evidence the captured output shows, with their place.
fn grounded_candidates(
    session_id: &str,
    captured_output: &[String],
    candidates: &[peon::PeonWorkflowObservation],
) -> Vec<(usize, crate::workflow_observations::ObservationCandidate)> {
    let grounded = candidates.iter().enumerate().filter(|(index, candidate)| {
        let is_grounded = peon::evidence_is_grounded(&candidate.evidence, captured_output);
        if !is_grounded {
            tracing::warn!(
                session_id,
                candidate_index = index,
                "dropping peon workflow observation: evidence not grounded in captured terminal output"
            );
        }
        is_grounded
    });
    grounded
        .map(|(index, candidate)| {
            let candidate = crate::workflow_observations::ObservationCandidate {
                kind: candidate.kind,
                description: candidate.description.clone(),
                evidence: candidate.evidence.clone(),
                problem_area: candidate.problem_area.clone(),
                reported_impact: candidate.reported_impact,
                confidence: Some(candidate.confidence),
            };
            (index, candidate)
        })
        .collect()
}

fn peon_observation_key(
    runtime_instance_id: &str,
    session_id: &str,
    run_generation: u64,
    first_revision: u64,
    last_revision: u64,
    candidate_index: usize,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"peon-v1|");
    hasher.update(runtime_instance_id.as_bytes());
    hasher.update(b"|");
    hasher.update(session_id.as_bytes());
    hasher.update(b"|");
    hasher.update(run_generation.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(first_revision.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(last_revision.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(candidate_index.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

fn is_retryable_observation_record_error(
    error: &crate::workflow_observations::RecordError,
) -> bool {
    matches!(
        error,
        crate::workflow_observations::RecordError::PersistFailed
            | crate::workflow_observations::RecordError::RateLimited
            | crate::workflow_observations::RecordError::Degraded
    )
}

pub(crate) fn resume_handle_conflicts(
    handle: &SessionHandle,
    metadata_ended: bool,
    has_tracked_pid: bool,
) -> bool {
    handle.info.lifecycle_phase == "ending"
        || handle.resume_in_progress
        || handle.terminal_attached
        || !metadata_ended
        || has_tracked_pid
}

struct ResumeRollback {
    workspace_path: PathBuf,
    metadata: metadata::SessionMetadata,
    terminal_size: Option<(u16, u16)>,
}

pub(crate) struct ResumeAdmission {
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    previous_handle: Option<SessionHandle>,
    rollback: Option<ResumeRollback>,
    committed: bool,
}

async fn finish_startup_cancellation(
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
) {
    let cancelled_owner = state
        .sessions
        .lock()
        .unwrap()
        .get(&id)
        .is_some_and(|handle| {
            handle.runtime.run_generation() == generation
                && (*handle.kill_tx.borrow() || handle.info.lifecycle_phase == "ending")
        });
    if cancelled_owner {
        crate::runtime::terminal_runtime::set_session_status_for_generation(
            &state, &id, generation, "killed",
        )
        .await;
        crate::runtime::terminal_runtime::schedule_session_ending_finalization(
            state,
            id,
            generation,
            "killed".into(),
        );
    }
}

async fn publish_startup_failure(
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    error: crate::startup_failure::StartupError,
    operation: crate::startup_failure::StartupOperation,
) -> SessionError {
    let Some(code) = error.code else {
        finish_startup_cancellation(state, id, generation).await;
        return SessionError::Conflict;
    };
    let failure = crate::startup_failure::StartupFailure::new(code, operation);
    let saved = failure.clone();
    let published = SessionApplication::new(state.clone())
        .change_status(
            &id,
            Some(generation),
            TransitionStatus::Terminal(TerminalStatus::Error),
            Some(saved),
        )
        .await
        .unwrap_or(false);
    if !published {
        finish_startup_cancellation(state, id, generation).await;
        return SessionError::Conflict;
    }
    crate::runtime::terminal_runtime::schedule_session_ending_finalization(
        state,
        id,
        generation,
        "error".into(),
    );
    SessionError::StartupFailed(failure)
}

/// The spawn-blocking body of a session status transition, run under the
/// prompt-authority transition lock.
fn transition_status_blocking(
    state: Arc<AppState>,
    id: String,
    status: TransitionStatus,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    startup_failure: Option<crate::startup_failure::StartupFailure>,
) -> bool {
    let _prompt_transition = state.prompt_transition_lock.lock().unwrap();
    let is_terminal = status.is_terminal();
    let Some(change) = apply_status_to_handle(
        &state,
        &id,
        status,
        expected_generation,
        startup_failure.as_ref(),
    ) else {
        return false;
    };
    let StatusChange {
        handle_decision,
        resume: session_resume,
        already_ending,
    } = change;
    let now = iso_now();
    loop {
        let ws_guard = state.workspace.lock().unwrap();
        let Some(ws) = ws_guard.as_ref() else {
            return handle_decision.unwrap_or(false);
        };
        let live_handle_phase = match live_handle_phase(&state, &id, expected_generation) {
            Ok(phase) => phase,
            Err(PhaseCheck::Retry) => {
                drop(ws_guard);
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            Err(PhaseCheck::Abort) => return false,
        };
        match persist_lifecycle_transition(
            ws,
            LifecyclePersist {
                id: &id,
                is_terminal,
                status,
                already_ending,
                live_phase: live_handle_phase,
                resume: session_resume,
                timestamp: now.clone(),
                had_live_handle: handle_decision.is_some(),
                previous: handle_decision.unwrap_or(false),
                startup_failure: startup_failure.clone(),
            },
        ) {
            PersistOutcome::Applied => {}
            PersistOutcome::NoSession => return false,
            PersistOutcome::SoftError(error, previous) => {
                tracing::warn!(session_id = %id, %error, "failed to persist lifecycle transition");
                // The owned process already changed lifecycle. Preserve
                // its live transition so terminal finalization still runs;
                // no durable event or successful metadata write is claimed.
                return previous;
            }
        }
        ws.metadata.append_event(
            &id,
            &metadata::Event {
                event_type: "session.status".into(),
                timestamp: now,
                status: status.as_str().into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
        return true;
    }
}

/// Shows a status on the live session. `None` if it may not take the status.
/// The caller holds the transition lock.
fn apply_status_to_handle(
    state: &Arc<AppState>,
    id: &str,
    status: TransitionStatus,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    startup_failure: Option<&crate::startup_failure::StartupFailure>,
) -> Option<StatusChange> {
    let is_terminal = status.is_terminal();
    let (handle_decision, resume, entered_running, entered_terminal, already_ending) = {
        let mut sessions = state.sessions.lock().unwrap();
        if startup_failure.is_some()
            && !sessions.get(id).is_some_and(|handle| {
                expected_generation == Some(handle.runtime.run_generation())
                    && !*handle.kill_tx.borrow()
                    && !matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
            })
        {
            return None;
        }
        let decision =
            transition_handle_session(&mut sessions, id, status.as_str(), expected_generation);
        match decision {
            HandleTransition::Aborted => return None,
            HandleTransition::Missing => (None, (None, None), false, false, false),
            HandleTransition::Applied {
                resume,
                entered_running,
                already_ending,
            } => {
                if let Some(failure) = startup_failure {
                    sessions.get_mut(id).unwrap().info.startup_failure = Some(failure.clone());
                }
                (
                    Some(true),
                    resume,
                    entered_running,
                    is_terminal,
                    already_ending,
                )
            }
        }
    };
    if entered_terminal {
        state.peon.last_output.write().unwrap().remove(id);
        state.peon.input_buf.write().unwrap().remove(id);
        // Authoritative final size for dead-session replay. Goes through the
        // same lock-serialized helper live-resize persistence uses
        // (`SessionApplication::persist_terminal_size`) so a live-resize write
        // deferred onto a blocking-pool thread can never land after this one
        // and clobber it with a stale size — see that operation's doc comment.
        // Must run before `ws_guard` below acquires `state.workspace`, since
        // this also locks it internally and the lock isn't reentrant.
        crate::session_application::SessionApplication::new(state.clone())
            .persist_terminal_size(id, true);
    } else if entered_running && state.peon.config.enabled {
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .entry(id.to_owned())
            .or_insert_with(tokio::time::Instant::now);
    }
    Some(StatusChange {
        handle_decision,
        resume,
        already_ending,
    })
}

/// The sessions-lock mutation step of a status transition.
fn transition_handle_session(
    sessions: &mut crate::session_registry::SessionRegistry,
    id: &str,
    status: &str,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
) -> HandleTransition {
    let is_terminal = matches!(status, "killed" | "ended" | "error");
    let Some(handle) = sessions.get_mut(id) else {
        if expected_generation.is_some() {
            return HandleTransition::Aborted;
        }
        return HandleTransition::Missing;
    };
    if expected_generation.is_some_and(|expected| handle.runtime.run_generation() != expected) {
        return HandleTransition::Aborted;
    }
    if !is_terminal && matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended") {
        return HandleTransition::Aborted;
    }
    if is_terminal && handle.info.lifecycle_phase == "ended" {
        return HandleTransition::Aborted;
    }
    let entered_running = !is_terminal && status == "running" && handle.info.status != "running";
    let already_ending = is_terminal && handle.info.lifecycle_phase == "ending";
    let now = iso_now();
    if is_terminal && !already_ending {
        crate::runtime::observed_status::mark_handle_ending(handle, now);
    } else if is_terminal {
        crate::runtime::observed_status::refresh_ending_handle(handle, now);
    } else {
        transition_handle_non_terminal(handle, status);
        handle.info.last_activity_at = Some(now);
    }
    let resume = (handle.info.resume.clone(), handle.info.resumed_from.clone());
    sessions.refresh_live_membership(id);
    HandleTransition::Applied {
        resume,
        entered_running,
        already_ending,
    }
}

/// Absorb a non-terminal status into the live handle.
fn transition_handle_non_terminal(handle: &mut SessionHandle, status: &str) {
    handle.info.status = status.to_string();
    handle.info.lifecycle_phase = if status == "creating" {
        "creating".to_string()
    } else {
        "active".to_string()
    };
    handle.info.lifecycle = if status == "creating" {
        "creating"
    } else {
        "alive"
    }
    .to_string();
    handle.info.connectivity = Some(connectivity_for_status(status).to_string());
    handle.info.terminal_outcome = terminal_outcome_for_status(status);
}

/// Guard the re-lookup of the live handle phase against generation drift.
fn inspect_live_phase(
    sessions: &std::collections::HashMap<String, SessionHandle>,
    id: &str,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
) -> Result<Option<String>, PhaseCheck> {
    let handle = sessions.get(id);
    if expected_generation.is_some_and(|expected| {
        !handle.is_some_and(|handle| handle.runtime.run_generation() == expected)
    }) {
        return Err(PhaseCheck::Abort);
    }
    Ok(handle.map(|handle| handle.info.lifecycle_phase.clone()))
}

/// A transition detached while waiting for the workspace lock must not
/// overwrite a live handle that has since entered its terminal lifecycle.
/// Persisted `ended` alone is not authoritative when a live handle is active:
/// it can be stale from an earlier process. Once the live generation is
/// ending, preserve a durable terminal status even before the finalizer
/// updates its live phase. If the session map is temporarily busy, retry
/// rather than treating contention as no handle.
fn live_handle_phase(
    state: &AppState,
    id: &str,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
) -> Result<Option<String>, PhaseCheck> {
    let sessions = match state.sessions.try_lock() {
        Ok(sessions) => sessions,
        Err(std::sync::TryLockError::WouldBlock) => return Err(PhaseCheck::Retry),
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
    };
    inspect_live_phase(&sessions, id, expected_generation)
}

/// One staged transition ready for durable persistence.
struct LifecyclePersist<'a> {
    id: &'a str,
    is_terminal: bool,
    status: TransitionStatus,
    already_ending: bool,
    live_phase: Option<String>,
    resume: (Option<harness::ResumeMemory>, Option<String>),
    /// Timestamp shared by the persisted mutation and the status event.
    timestamp: String,
    had_live_handle: bool,
    /// The live decision the caller falls back to when persistence fails.
    previous: bool,
    startup_failure: Option<crate::startup_failure::StartupFailure>,
}

/// Persist one lifecycle transition. Event bookkeeping is left to the caller,
/// which owns `applied`; this helper covers only `mutate_session_optional`.
fn persist_lifecycle_transition(
    ws: &WorkspaceState,
    request: LifecyclePersist<'_>,
) -> PersistOutcome {
    let scope = if request.is_terminal {
        WriteScope::ATTENTION
    } else {
        WriteScope::NONE
    };
    let stored = ws
        .metadata
        .mutate_session_optional(request.id, scope, |meta| {
            let applied = metadata::lifecycle_mutations::LifecycleMutation::Transition {
                status: request.status.as_str().into(),
                had_live_handle: request.had_live_handle,
                already_ending: request.already_ending,
                live_phase: request.live_phase.clone(),
                resume: request.resume.0,
                resumed_from: request.resume.1,
                timestamp: request.timestamp.clone(),
                startup_failure: request.startup_failure,
            }
            .apply(meta)
            .is_some();
            Ok(applied)
        });
    match stored {
        Ok(Some(_)) => PersistOutcome::Applied,
        Ok(None) => PersistOutcome::NoSession,
        Err(error) => PersistOutcome::SoftError(error, request.previous),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptEvent {
    Open,
    Submitted,
    Idle,
    ClearDialog,
    ClearUrl,
}

/// Exact event/status combinations from ADR 0073. Nothing else changes attention.
fn prompt_request_shape(
    source: &str,
    event: Option<&str>,
    notification_type: Option<&str>,
    status: &str,
) -> Result<(&'static str, PromptEvent), SessionError> {
    let (harness, action) = match (source, event, notification_type, status) {
        (
            "claude_hook",
            Some("Notification"),
            Some("permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog"),
            "waiting_for_input",
        ) => ("claude-code", PromptEvent::Open),
        ("claude_hook", Some("UserPromptSubmit"), None, "working") => {
            ("claude-code", PromptEvent::Submitted)
        }
        ("claude_hook", Some("Notification"), Some("idle_prompt"), "idle") => {
            ("claude-code", PromptEvent::Idle)
        }
        ("claude_hook", Some("Notification"), Some("elicitation_response"), "working") => {
            ("claude-code", PromptEvent::ClearDialog)
        }
        ("claude_hook", Some("Notification"), Some("elicitation_complete"), "working") => {
            ("claude-code", PromptEvent::ClearUrl)
        }
        (
            "copilot_hook",
            Some("notification"),
            Some("permission_prompt" | "elicitation_dialog"),
            "waiting_for_input",
        ) => ("copilot", PromptEvent::Open),
        ("copilot_hook", Some("userPromptSubmitted"), None, "working") => {
            ("copilot", PromptEvent::Submitted)
        }
        _ => return Err(SessionError::EmptyBadRequest),
    };
    Ok((harness, action))
}

/// Stale-observed-at check against already-accepted hook receipts and commits.
fn prompt_stale(
    handle: &SessionHandle,
    observed_at: Option<chrono::DateTime<chrono::Utc>>,
    receipt_sequence: u64,
    committed_input_at: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    let Some(timestamp) = observed_at else {
        return false;
    };
    handle
        .runtime
        .last_hook_attention_at
        .is_some_and(|previous| {
            timestamp < previous
                || (timestamp == previous
                    && handle
                        .runtime
                        .last_hook_attention_sequence
                        .is_some_and(|previous| receipt_sequence <= previous))
        })
        || committed_input_at.is_some_and(|accepted_at| timestamp <= accepted_at)
}

/// Commit one prompt-authority record; errors map to session errors.
fn merge_prompt_record(
    metadata: &metadata::MetadataStore,
    id: &str,
    status: PromptStatus,
) -> Result<Option<metadata::session_transactions::RevisionedSession>, SessionError> {
    let result = match status {
        PromptStatus::Wait => metadata.merge_prompt_authority_wait_record(id),
        PromptStatus::Idle => metadata.merge_prompt_authority_idle_record(id),
        PromptStatus::Work => metadata.merge_prompt_authority_work_record(id),
        PromptStatus::Unknown => metadata.merge_prompt_authority_status_record(id, status),
    };
    match result {
        Ok(record) => Ok(record),
        Err(metadata::AttentionMergeResult::NotFound) => Err(SessionError::NotFound),
        Err(metadata::AttentionMergeResult::PersistFailed) => {
            Err(SessionError::Internal("application operation failed"))
        }
        Err(_) => Err(SessionError::EmptyBadRequest),
    }
}

/// Apply one committed prompt record to the live handle and its hook receipt.
fn apply_prompt_commit(
    handle: &mut SessionHandle,
    committed: Option<&metadata::SessionMetadata>,
    next_kind: Option<crate::runtime::session_runtime::RuntimePromptKind>,
    observed_at: Option<chrono::DateTime<chrono::Utc>>,
    receipt_sequence: u64,
) {
    if let Some(committed) = committed {
        crate::runtime::observed_status::mirror_committed_attention(
            handle,
            committed,
            crate::runtime::observed_status::AttentionMirrorOptions::prompt_commit(next_kind),
        );
    }
    if let Some(observed_at) = observed_at {
        handle.runtime.last_hook_attention_at = Some(observed_at);
        handle.runtime.last_hook_attention_sequence = Some(receipt_sequence);
    }
}

fn publish_queued_prompt_wait(
    state: &AppState,
    id: &str,
    handle: &mut SessionHandle,
    committed: Option<&metadata::SessionMetadata>,
    queued: &crate::runtime::prompt_authority::QueuedPromptWait,
) {
    handle.pending_work_signal = None;
    if let Some(committed) = committed {
        crate::runtime::observed_status::mirror_committed_attention(
            handle,
            committed,
            crate::runtime::observed_status::AttentionMirrorOptions::prompt_commit(Some(
                queued.prompt_kind,
            )),
        );
    }
    handle.runtime.last_hook_attention_at = queued.observed_at;
    handle.runtime.last_hook_attention_sequence = Some(queued.receipt_sequence);
    if let Some(cwd) = queued.cwd.as_deref() {
        state
            .peon
            .reported_cwd
            .write()
            .unwrap()
            .insert(id.to_string(), cwd.to_string());
    }
}

/// One validated prompt event, checked against the live session it names.
struct PromptReport {
    claude_prompt: Option<crate::runtime::prompt_authority::ClaudePrompt>,
    id: String,
    harness_id: &'static str,
    action: PromptEvent,
    generation: String,
    native_session_id: String,
    notification_type: Option<String>,
    observed_at: Option<chrono::DateTime<chrono::Utc>>,
    cwd: Option<String>,
}

#[derive(Clone, Copy)]
struct PromptReportReceipt {
    sequence: u64,
    committed_input: u64,
}

impl PromptReport {
    /// Gives the event its place in arrival order. An open identity reset keeps
    /// a new prompt until it is committed.
    fn receive(&self, handle: &mut SessionHandle) -> Result<PromptReportReceipt, SessionError> {
        handle.runtime.hook_receipt_sequence =
            handle.runtime.hook_receipt_sequence.saturating_add(1);
        let receipt_sequence = handle.runtime.hook_receipt_sequence;
        let authority = crate::runtime::prompt_authority::registry();
        let committed = handle.runtime.committed_input_at;
        if prompt_stale(handle, self.observed_at, receipt_sequence, committed)
            || !authority.generation_matches(&self.id, self.harness_id, &self.generation)
        {
            return Err(SessionError::EmptyBadRequest);
        }
        if self.action == PromptEvent::Open
            && authority.queue_prompt_wait(
                &self.id,
                self.harness_id,
                &self.generation,
                &self.native_session_id,
                self.notification_type
                    .as_deref()
                    .expect("validated prompt notification type"),
                self.observed_at,
                receipt_sequence,
                handle.runtime.committed_input_sequence,
                self.cwd.as_deref(),
            )
        {
            return Err(SessionError::Accepted);
        }
        Ok(PromptReportReceipt {
            sequence: receipt_sequence,
            // SQL admission can run after another input has already arrived.
            committed_input: handle.runtime.committed_input_sequence,
        })
    }

    /// The prompt kind to commit, or `None` when nothing needs saving.
    fn admit(
        &self,
        handle: &mut SessionHandle,
        native_id: Option<&str>,
        receipt: PromptReportReceipt,
    ) -> Result<
        Option<(
            Option<crate::runtime::session_runtime::RuntimePromptKind>,
            PromptStatus,
        )>,
        SessionError,
    > {
        let authority = crate::runtime::prompt_authority::registry();
        if authority.identity_reset_pending(&self.id)
            || native_id != Some(self.native_session_id.as_str())
            || !authority.native_id_matches(
                &self.id,
                self.harness_id,
                &self.generation,
                &self.native_session_id,
            )
        {
            return Err(SessionError::EmptyBadRequest);
        }
        let mut status = match self.action {
            PromptEvent::Open => PromptStatus::Wait,
            PromptEvent::Idle => PromptStatus::Idle,
            _ => PromptStatus::Work,
        };
        if self.harness_id == "claude-code" && self.action == PromptEvent::Submitted {
            use crate::runtime::prompt_authority::Submission;
            let bound = authority.claude_submission(
                &self.id,
                &self.generation,
                &self.native_session_id,
                (receipt.committed_input, receipt.sequence),
                self.claude_prompt,
            );
            if handle.runtime.claude_native {
                match bound {
                    Submission::Duplicate => return Ok(None),
                    Submission::Unbound if handle.info.attention.as_deref() == Some("working") => {
                        return Ok(None)
                    }
                    Submission::Unbound => status = PromptStatus::Unknown,
                    Submission::Bound => {}
                }
            }
        }
        if handle.runtime.claude_native {
            // A delayed idle_prompt lacks a turn identity. Only a matched stop
            // and independent inventory can supply readiness for these runs.
            if self.action == PromptEvent::Idle {
                return Ok(None);
            }
            if self.action == PromptEvent::Submitted {
                if handle.runtime.active_prompt_kind.is_some()
                    || matches!(handle.info.attention_source(), Some("agent" | "user"))
                    || matches!(
                        handle.info.attention.as_deref(),
                        Some("failed" | "blocked" | "capped")
                    )
                {
                    return Ok(None);
                }
                return Ok(Some((None, status)));
            }
        }
        // A turn event cannot establish prompt authority or suppress Peon's
        // fallback through an attention write before the first real prompt.
        if self.action != PromptEvent::Open && !authority.is_active(&self.id) {
            // Still retain the authenticated event order: asynchronous older
            // prompt notifications must not activate a superseded wait.
            handle.runtime.last_hook_attention_at = self.observed_at;
            handle.runtime.last_hook_attention_sequence = Some(receipt.sequence);
            return Ok(None);
        }
        Ok(
            match resolve_next_prompt_kind(
                self.harness_id,
                self.action,
                handle.runtime.active_prompt_kind,
                self.notification_type.as_deref(),
            ) {
                PromptKindTransition::Apply(next_kind) => Some((next_kind, status)),
                PromptKindTransition::Skip => None,
            },
        )
    }

    fn publish(
        &self,
        state: &AppState,
        handle: &mut SessionHandle,
        committed: Option<&metadata::SessionMetadata>,
        next_kind: Option<crate::runtime::session_runtime::RuntimePromptKind>,
        receipt_sequence: u64,
    ) -> Result<(), SessionError> {
        let authority = crate::runtime::prompt_authority::registry();
        if !authority.generation_matches(&self.id, self.harness_id, &self.generation)
            || (self.action == PromptEvent::Open
                && (authority.identity_reset_pending(&self.id)
                    || !authority.activate(
                        &self.id,
                        self.harness_id,
                        &self.generation,
                        &self.native_session_id,
                    )))
        {
            return Err(SessionError::EmptyBadRequest);
        }
        handle.pending_work_signal = None;
        apply_prompt_commit(
            handle,
            committed,
            next_kind,
            self.observed_at,
            receipt_sequence,
        );
        if let Some(cwd) = self.cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
            update_reported_attention_cwd(state, &self.id, cwd.to_string());
        }
        Ok(())
    }
}

struct ValidatedPromptAttention<'a> {
    harness_id: &'static str,
    action: PromptEvent,
    generation: &'a str,
    observed_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Validate stateless prompt-authority request shape, token, and source timestamp.
fn validate_prompt_attention_request<'a>(
    request: &PromptAttentionRequest<'a>,
) -> Result<ValidatedPromptAttention<'a>, SessionError> {
    let (harness_id, action) = prompt_request_shape(
        request.source,
        request.event,
        request.notification_type,
        request.status,
    )?;
    let generation = request.generation.ok_or(SessionError::EmptyBadRequest)?;
    let token = request.token.ok_or(SessionError::EmptyBadRequest)?;
    if request.native_session_id.is_empty()
        || !crate::runtime::terminal_runtime::verify_workflow_report_token(request.id, token)
    {
        return Err(SessionError::EmptyBadRequest);
    }
    // Claude supplies no source timestamp; preserve receipt order instead
    // of treating an optional caller field as upstream timing evidence.
    let observed_at = if harness_id == "copilot" {
        Some(
            parse_hook_observed_at(request.observed_at.ok_or(SessionError::EmptyBadRequest)?)
                .map_err(|_| SessionError::EmptyBadRequest)?,
        )
    } else {
        None
    };
    Ok(ValidatedPromptAttention {
        harness_id,
        action,
        generation,
        observed_at,
    })
}

enum PromptKindTransition {
    Skip,
    Apply(Option<crate::runtime::session_runtime::RuntimePromptKind>),
}

/// Resolve the next active prompt kind for a validated prompt-authority event,
/// or `Skip` when the event is a no-op against the current prompt state.
fn resolve_next_prompt_kind(
    harness_id: &str,
    action: PromptEvent,
    current_kind: Option<crate::runtime::session_runtime::RuntimePromptKind>,
    notification_type: Option<&str>,
) -> PromptKindTransition {
    use crate::runtime::session_runtime::{ClaudeElicitation, RuntimePromptKind};
    match action {
        PromptEvent::Open => {
            PromptKindTransition::Apply(Some(RuntimePromptKind::for_notification(
                harness_id,
                current_kind,
                notification_type.expect("validated prompt type"),
            )))
        }
        PromptEvent::Submitted => PromptKindTransition::Apply(None),
        PromptEvent::Idle if current_kind.is_some_and(RuntimePromptKind::is_elicitation) => {
            PromptKindTransition::Skip
        }
        PromptEvent::Idle => PromptKindTransition::Apply(None),
        PromptEvent::ClearDialog
            if current_kind
                == Some(RuntimePromptKind::ClaudeElicitation(
                    ClaudeElicitation::Dialog,
                )) =>
        {
            PromptKindTransition::Apply(None)
        }
        PromptEvent::ClearUrl
            if current_kind
                == Some(RuntimePromptKind::ClaudeElicitation(ClaudeElicitation::Url)) =>
        {
            PromptKindTransition::Apply(None)
        }
        PromptEvent::ClearDialog | PromptEvent::ClearUrl => PromptKindTransition::Skip,
    }
}

/// True when the live handle belongs to an active, alive runtime for `harness_id`.
fn handle_is_active_for_harness(handle: &SessionHandle, harness_id: &str) -> bool {
    handle.info.lifecycle == "alive"
        && handle.info.lifecycle_phase == "active"
        && (handle.info.harness_id.as_deref() == Some(harness_id)
            || handle.info.harness.as_deref() == Some(harness_id))
}

/// True when the terminal-status recorder owns live attention for `profile`.
fn terminal_status_active_for(
    handle: Option<&SessionHandle>,
    profile: crate::runtime::terminal_status::Profile,
) -> bool {
    handle.is_some_and(|handle| {
        handle.runtime.terminal_status_active
            && handle.runtime.terminal_status_profile == Some(profile)
    })
}

/// Every live check before an attention merge. `Some` ends it without a write.
/// Pass `rearm_capacity = false` on SQL `Write::recheck` so a single hook
/// report only advances the Antigravity capacity boundary once (at admission).
fn admit_attention_signal(
    mut session: Option<&mut SessionHandle>,
    signal: &AttentionMergeSignal,
    accepted_input_at: Option<chrono::DateTime<chrono::Utc>>,
    rearm_capacity: bool,
    require_alive: impl FnOnce(Option<&SessionHandle>) -> Result<(), SessionError>,
) -> Result<Option<metadata::AttentionMergeResult>, SessionError> {
    let handle = session.as_deref();
    if let Some(stop) = suppress_codex_hook_terminal(handle, signal) {
        return Ok(Some(stop));
    }
    reject_agent_prompt_harness(signal, handle)?;
    validate_activation_authority(signal)?;
    reject_mismatched_opencode_authority(handle, signal)?;
    require_alive(handle)?;
    if let Some(stop) = suppress_active_work_opencode(handle, signal)
        .or_else(|| reject_stale_hook_observation(handle, signal, accepted_input_at))
    {
        return Ok(Some(stop));
    }
    if signal.merge_source() == "antigravity_hook" {
        if let Some(handle) = session.as_deref_mut() {
            // Only authenticated PreInvocation can report Working. A new
            // invocation can occur without another native Working frame.
            if rearm_capacity
                && signal.observed_status == "working"
                && handle.capacity.session_only_latch
                && signal.observed_at.is_some_and(|observed| {
                    handle
                        .runtime
                        .usage_limit_latched_at
                        .is_none_or(|capped| observed > capped)
                })
            {
                handle
                    .capacity
                    .rearm_session_only_work_recheck(handle.output_buffer.revision());
            }
            if terminal_status_active_for(
                Some(handle),
                crate::runtime::terminal_status::Profile::Antigravity,
            ) {
                return Ok(Some(metadata::AttentionMergeResult::Ignored));
            }
        }
    }
    Ok(None)
}

/// The terminal-status recorder owns live attention for its window; a hook
/// merge cannot add to it.
fn suppress_codex_hook_terminal(
    handle: Option<&SessionHandle>,
    signal: &AttentionMergeSignal,
) -> Option<metadata::AttentionMergeResult> {
    (signal.source == "codex_hook"
        && terminal_status_active_for(handle, crate::runtime::terminal_status::Profile::Codex))
    .then_some(metadata::AttentionMergeResult::Ignored)
}

/// Registry-active prompt harnesses reject plain agent reports.
fn reject_agent_prompt_harness(
    signal: &AttentionMergeSignal,
    handle: Option<&SessionHandle>,
) -> Result<(), SessionError> {
    if signal.source == "agent"
        && !signal.activate_work_hook
        && handle.is_some_and(|handle| {
            matches!(
                handle
                    .info
                    .harness_id
                    .as_deref()
                    .or(handle.info.harness.as_deref()),
                Some("claude-code" | "copilot")
            )
        })
        && crate::runtime::prompt_authority::registry().is_active(&signal.session_id)
    {
        return Err(SessionError::EmptyBadRequest);
    }
    Ok(())
}

/// An activation request needs an opencode report authority token.
fn validate_activation_authority(signal: &AttentionMergeSignal) -> Result<(), SessionError> {
    if signal.activate_work_hook && signal.source == "agent" && signal.opencode_authority.is_none()
    {
        return Err(SessionError::EmptyBadRequest);
    }
    Ok(())
}

/// An opencode authority token must belong to this live opencode runtime.
fn reject_mismatched_opencode_authority(
    handle: Option<&SessionHandle>,
    signal: &AttentionMergeSignal,
) -> Result<(), SessionError> {
    let Some(authority) = &signal.opencode_authority else {
        return Ok(());
    };
    let same_live_runtime = handle.is_some_and(|handle| {
        handle.runtime.matches_identity(&authority.runtime_identity)
            && handle_is_active_for_harness(handle, authority.harness)
    });
    if !same_live_runtime
        || !crate::runtime::terminal_runtime::verify_workflow_report_token(
            &signal.session_id,
            &authority.token,
        )
    {
        return Err(SessionError::EmptyBadRequest);
    }
    Ok(())
}

/// Require-alive merges need an alive durable session and, for activation
/// hooks, a live handle to carry the work-hook flag.
fn require_alive_session(
    workspace: &WorkspaceState,
    handle: Option<&SessionHandle>,
    signal: &AttentionMergeSignal,
) -> Result<(), SessionError> {
    if !signal.require_alive {
        return Ok(());
    }
    match workspace.metadata.read_session(&signal.session_id) {
        None => return Err(SessionError::NotFound),
        Some(meta) if meta.lifecycle != "alive" => {
            return Err(SessionError::EmptyBadRequest);
        }
        Some(_) => {}
    }
    if signal.activate_work_hook && handle.is_none() {
        return Err(SessionError::Conflict);
    }
    Ok(())
}

/// The opencode active-work-hook already owns input attention.
fn suppress_active_work_opencode(
    handle: Option<&SessionHandle>,
    signal: &AttentionMergeSignal,
) -> Option<metadata::AttentionMergeResult> {
    if signal.source == "agent"
        && !signal.activate_work_hook
        && handle.is_some_and(|handle| {
            handle.active_work_hook
                && (handle.info.harness_id.as_deref() == Some("opencode")
                    || handle.info.harness.as_deref() == Some("opencode"))
        })
    {
        return Some(metadata::AttentionMergeResult::Ignored);
    }
    None
}

/// Observed-at older than the last accepted receipt is stale.
fn reject_stale_hook_observation(
    handle: Option<&SessionHandle>,
    signal: &AttentionMergeSignal,
    accepted_input_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Option<metadata::AttentionMergeResult> {
    if !signal.reject_stale_observed_at {
        return None;
    }
    if signal.observed_at.is_some_and(|timestamp| {
        handle.is_some_and(|handle| {
            handle
                .runtime
                .last_hook_attention_at
                .is_some_and(|previous| {
                    timestamp < previous
                        || (timestamp == previous
                            && signal.hook_receipt_sequence.is_none_or(|sequence| {
                                handle
                                    .runtime
                                    .last_hook_attention_sequence
                                    .is_none_or(|previous| sequence <= previous)
                            }))
                })
                || accepted_input_at.is_some_and(|accepted_at| timestamp <= accepted_at)
        })
    }) {
        return Some(metadata::AttentionMergeResult::Ignored);
    }
    None
}

/// Apply one accepted attention merge to the live handle.
fn bind_accepted_attention(
    handle: &mut SessionHandle,
    stored: Option<&metadata::SessionMetadata>,
    signal: &AttentionMergeSignal,
) {
    handle.runtime.next_prompt.clear();
    apply_live_attention_fields(
        &mut handle.info,
        &mut handle.runtime.attention_owner,
        &signal.observed_status,
        signal.message.as_deref(),
        &signal.source,
        signal.confidence,
    );
    crate::runtime::observed_status::set_live_attention_reason(
        &mut handle.info,
        signal
            .opencode_authority
            .as_ref()
            .and_then(|authority| authority.attention_reason),
    );
    if let Some(stored) = stored {
        if signal.opencode_authority.is_some() {
            handle.info.summary = stored.summary.clone();
        }
        handle.info.provenance = stored.provenance.clone();
        handle.info.metadata_source = Some(stored.metadata_source.clone());
        handle.info.metadata_confidence = Some(stored.metadata_confidence);
        if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&stored.last_activity) {
            let at = parsed.with_timezone(&chrono::Utc);
            if at > handle.runtime.last_interactive_at {
                handle.runtime.record_interactive_activity(at);
            }
        }
    }
    if signal.observed_status == "working" {
        handle.runtime.clear_auto_archive_warning();
    }
    if signal.update_hook_timestamp {
        if let Some(observed_at) = signal.observed_at {
            handle.runtime.last_hook_attention_at = Some(observed_at);
            handle.runtime.last_hook_attention_sequence = signal.hook_receipt_sequence;
        }
    }
    if signal.activate_work_hook {
        handle.active_work_hook = true;
        handle.runtime.attention_owner.accepted_write();
        handle.info.needs_user_input = None;
        handle.info.detected_question = None;
        handle.info.suggested_options = None;
    }
    if signal.clear_pending_work_signal {
        handle.pending_work_signal = None;
    }
    match &signal.debug_hint_mutation {
        Some(DebugHintMutation::Preserve) | None => {}
        Some(DebugHintMutation::Clear) => {
            handle.info.usage_limit_reset_hint = None;
        }
        Some(DebugHintMutation::Set(message)) => {
            handle.info.usage_limit_reset_hint = Some(message.clone());
        }
    }
}

/// A protected prompt harness either finishes the report inline or continues.
enum PromptReceipt {
    Continue {
        protected: bool,
        hook_receipt_sequence: Option<u64>,
    },
    Completed(Result<(), SessionError>),
}

/// Track protected prompt-harness receipt bookkeeping before attention merging.
fn prompt_protected_receipt(
    app: &SessionApplication,
    id: &str,
    signal: &AttentionSignal,
) -> Result<PromptReceipt, SessionError> {
    let _transition = app.state.prompt_transition_lock.lock().unwrap();
    let mut sessions = app.state.sessions.lock().unwrap();
    let protected = sessions
        .get_mut(id)
        .and_then(|handle| {
            let harness = handle
                .info
                .harness_id
                .as_deref()
                .or(handle.info.harness.as_deref());
            let protected = matches!(harness, Some("claude-code" | "copilot"));
            let active_work_hook = handle.active_work_hook;
            let sequence = if protected {
                handle.runtime.hook_receipt_sequence =
                    handle.runtime.hook_receipt_sequence.saturating_add(1);
                Some(handle.runtime.hook_receipt_sequence)
            } else {
                None
            };
            Some((
                protected,
                harness == Some("claude-code"),
                active_work_hook,
                sequence,
            ))
        })
        .unwrap_or((false, false, false, None));
    drop(sessions);
    let (protected_prompt_harness, claude_harness, active_work_hook, hook_receipt_sequence) =
        protected;
    if protected_prompt_harness {
        if crate::runtime::prompt_authority::registry().is_active(id) {
            return Err(SessionError::EmptyBadRequest);
        }
        if claude_harness
            && active_work_hook
            && signal.source.is_none()
            && signal.status == "working"
        {
            let observed_at = signal
                .observed_at
                .as_deref()
                .map(parse_hook_observed_at)
                .transpose()
                .map_err(|_| SessionError::EmptyBadRequest)?
                .ok_or(SessionError::EmptyBadRequest)?;
            let accepted_input_at = app
                .state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .and_then(|handle| handle.runtime.accepted_input_at);
            if accepted_input_at.is_some_and(|accepted_at| observed_at <= accepted_at) {
                return Ok(PromptReceipt::Completed(
                    app.workspace_exists()
                        .then_some(())
                        .ok_or(SessionError::Conflict),
                ));
            }
            clear_claude_capacity_after_working(&app.state, id, observed_at);
            return Ok(PromptReceipt::Completed(Ok(())));
        }
    }
    Ok(PromptReceipt::Continue {
        protected: protected_prompt_harness,
        hook_receipt_sequence,
    })
}

/// An opencode hook report needs an authenticated live runtime authority.
fn opencode_report_authority(
    app: &SessionApplication,
    id: &str,
    signal: &AttentionSignal,
) -> Result<Option<OpenCodeReportAuthority>, SessionError> {
    let Some(harness) = token_hook_harness(signal.source.as_deref()) else {
        return Ok(None);
    };
    let token = signal
        .report_token
        .as_deref()
        .ok_or(SessionError::EmptyBadRequest)?;
    if !crate::runtime::terminal_runtime::verify_workflow_report_token(id, token) {
        return Err(SessionError::EmptyBadRequest);
    }
    let runtime_identity = app
        .state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .filter(|handle| {
            handle.info.lifecycle == "alive"
                && handle.info.lifecycle_phase == "active"
                && (handle.info.harness_id.as_deref() == Some(harness)
                    || handle.info.harness.as_deref() == Some(harness))
        })
        .map(|handle| handle.runtime.identity())
        .ok_or(SessionError::EmptyBadRequest)?;
    let event = signal
        .event
        .as_deref()
        .ok_or(SessionError::EmptyBadRequest)?;
    if signal.observed_at.is_none() || !hook_event_allows_status(harness, event, &signal.status) {
        return Err(SessionError::EmptyBadRequest);
    }
    let attention_reason =
        opencode_attention_reason(harness, event, &signal.status, signal.message.as_deref());
    Ok(Some(OpenCodeReportAuthority {
        harness,
        token: token.to_owned(),
        runtime_identity,
        attention_reason,
    }))
}

fn opencode_attention_reason(
    harness: &str,
    event: &str,
    status: &str,
    message: Option<&str>,
) -> Option<crate::session_types::AttentionReason> {
    if harness != "opencode" || status != "waiting_for_input" {
        return None;
    }
    match message {
        Some("OpenCode is asking for a permission decision") => {
            Some(crate::session_types::AttentionReason::Approval)
        }
        Some("OpenCode is asking for an answer") => {
            Some(crate::session_types::AttentionReason::Question)
        }
        Some("OpenCode needs an answer or permission decision") => None,
        None => match event {
            "permission.asked" => Some(crate::session_types::AttentionReason::Approval),
            "question.asked" | "form.created" => {
                Some(crate::session_types::AttentionReason::Question)
            }
            _ => None,
        },
        Some(_) => None,
    }
}

/// Whether the source identifies a report-token-checked hook (OpenCode or Antigravity).
fn opencode_hook_by_source(source: &Option<String>) -> bool {
    token_hook_harness(source.as_deref()).is_some()
}

/// Accepted attention merges refresh the reported working directory and drop
/// non-descriptive buffered input that attention now explains.
fn note_accepted_attention_buffers(state: &AppState, id: &str, cwd: Option<String>) {
    if let Some(cwd) = cwd {
        update_reported_attention_cwd(state, id, cwd);
    }
    let mut bufs = state.peon.input_buf.write().unwrap();
    if bufs
        .get(id)
        .is_some_and(|buf| !peon::is_descriptive_input(buf))
    {
        bufs.remove(id);
    }
}

fn update_reported_attention_cwd(state: &AppState, id: &str, cwd: String) {
    let mut reported = state.peon.reported_cwd.write().unwrap();
    if reported.get(id) != Some(&cwd) {
        reported.insert(id.to_string(), cwd);
        state.updates.session_inputs_changed();
    }
}

/// One authenticated prompt-attention notification awaiting validation.
pub(crate) struct PromptAttentionRequest<'a> {
    pub id: &'a str,
    pub source: &'a str,
    pub event: Option<&'a str>,
    pub notification_type: Option<&'a str>,
    pub native_session_id: &'a str,
    pub status: &'a str,
    pub generation: Option<&'a str>,
    pub observed_at: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub token: Option<&'a str>,
}

impl ResumeAdmission {
    pub(crate) fn generation(&self) -> crate::runtime::session_runtime::RuntimeGeneration {
        self.generation
    }

    pub(crate) fn arm_rollback(
        &mut self,
        workspace_path: PathBuf,
        metadata: metadata::SessionMetadata,
        terminal_size: Option<(u16, u16)>,
    ) {
        self.rollback = Some(ResumeRollback {
            workspace_path,
            metadata,
            terminal_size,
        });
    }

    pub(crate) fn commit(mut self) {
        self.committed = true;
        self.previous_handle = None;
        self.rollback = None;
    }
}

impl Drop for ResumeAdmission {
    fn drop(&mut self) {
        if self.committed {
            return;
        }

        let mut retired = None;
        let restored_generation = {
            let _projection = self
                .state
                .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
            let revocation = {
                let sessions = self.state.sessions.lock().unwrap();
                sessions
                    .get(&self.id)
                    .filter(|h| {
                        h.runtime.run_generation() == self.generation
                            && h.resume_in_progress
                            && !h.runtime.startup_spawned()
                    })
                    .and_then(|h| h.runtime.evaluation_revocation.clone())
            };
            if let Some(handle) = &revocation {
                handle.close();
            }
            let mut sessions = self.state.sessions.lock().unwrap();
            if !sessions.get(&self.id).is_some_and(|handle| {
                handle.runtime.run_generation() == self.generation
                    && handle.resume_in_progress
                    && !handle.runtime.startup_spawned()
            }) {
                None
            } else {
                match self.previous_handle.take() {
                    Some(previous) => {
                        let generation = previous.runtime.run_generation();
                        retired = sessions.insert(self.id.clone(), previous);
                        Some(Some(generation))
                    }
                    None => {
                        retired = sessions.remove(&self.id);
                        Some(None)
                    }
                }
            }
        };
        drop(retired);
        let Some(restored_generation) = restored_generation else {
            return;
        };

        let Some(rollback) = self.rollback.take() else {
            return;
        };
        let ws_guard = self.state.workspace.lock().unwrap();
        let Some(ws) = ws_guard
            .as_ref()
            .filter(|workspace| workspace.path == rollback.workspace_path)
        else {
            return;
        };
        // Another resume may claim the restored handle while cancellation is
        // waiting for the workspace lock. Recheck the post-rollback registry
        // state and keep the sessions lock through both persisted restorations
        // so a newer generation can never be overwritten after this check.
        let sessions = self.state.sessions.lock().unwrap();
        let still_owns_persisted_rollback = match restored_generation {
            Some(generation) => sessions
                .get(&self.id)
                .is_some_and(|handle| handle.runtime.run_generation() == generation),
            None => !sessions.contains_key(&self.id),
        };
        if !still_owns_persisted_rollback {
            return;
        }
        if ws
            .metadata
            .mutate_session(&self.id, WriteScope::ATTENTION, |current| {
                let saved = &rollback.metadata;
                current.status = saved.status.clone();
                current.lifecycle_phase = saved.lifecycle_phase.clone();
                current.lifecycle = saved.lifecycle.clone();
                current.connectivity = saved.connectivity.clone();
                current.terminal_outcome = saved.terminal_outcome.clone();
                current.startup_failure = saved.startup_failure.clone();
                current.pending_terminal_status = saved.pending_terminal_status.clone();
                current.ending_observed_status_snapshot =
                    saved.ending_observed_status_snapshot.clone();
                current.final_observed_status_snapshot =
                    saved.final_observed_status_snapshot.clone();
                current.resume = saved.resume.clone();
                current.resume_options = saved.resume_options.clone();
                current.harness_session_id_source = saved.harness_session_id_source.clone();
                current.harness_session_id_confidence = saved.harness_session_id_confidence;
                current.harness_session_id_captured_at =
                    saved.harness_session_id_captured_at.clone();
                current.resumed_from = saved.resumed_from.clone();
                if current.attention_source() != "user" {
                    current.attention = saved.attention.clone();
                    current.observed_status = saved.observed_status.clone();
                    current.needs_user_input = saved.needs_user_input;
                    current.detected_question = saved.detected_question.clone();
                    current.suggested_options = saved.suggested_options.clone();
                    current.provenance.attention_source = saved.provenance.attention_source.clone();
                    current.provenance.attention_confidence = saved.provenance.attention_confidence;
                    current.provenance.attention_origin = Some("legacy_unknown".into());
                }
                Ok(())
            })
            .is_err()
        {
            return;
        }
        match rollback.terminal_size {
            Some((cols, rows)) => ws.metadata.write_terminal_size(&self.id, cols, rows),
            None => ws.metadata.clear_terminal_size(&self.id),
        }
    }
}

pub(crate) fn try_install_claimed_resume_handle(
    state: &Arc<AppState>,
    id: &str,
    replacement: SessionHandle,
    metadata_ended: bool,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
) -> Result<ResumeAdmission, ()> {
    if !metadata_ended {
        return Err(());
    }
    install_resume_handle(state, id, replacement, expected_generation, |ws| {
        let Ok(Some(record)) = ws.metadata.try_read_revisioned_session(id) else {
            return false;
        };
        let organization = &ws.metadata.organization;
        let state = organization.state(id, &record.metadata.created_at, true, false);
        !organization.pending(id)
            && state.is_ok_and(|(state, _)| state != crate::session_archive::SessionState::Archived)
    })
}

/// Puts the new run of an ended session in place of its previous handle.
fn install_resume_handle(
    state: &Arc<AppState>,
    id: &str,
    mut replacement: SessionHandle,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    allowed: impl FnOnce(&WorkspaceState) -> bool,
) -> Result<ResumeAdmission, ()> {
    let _projection =
        state.lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace.as_ref().ok_or(())?;
    if !allowed(ws) {
        return Err(());
    }
    let sessions = state.sessions.lock().unwrap();
    let current_generation = sessions
        .get(id)
        .map(|handle| handle.runtime.run_generation());
    let has_tracked_pid = state.session_pids.lock().unwrap().contains_key(id);
    if current_generation != expected_generation
        || has_tracked_pid
        || sessions
            .get(id)
            .is_some_and(|handle| resume_handle_conflicts(handle, true, has_tracked_pid))
    {
        return Err(());
    }

    let before = sessions.get(id).map(|h| h.runtime.identity());
    let revocation = sessions
        .get(id)
        .and_then(|h| h.runtime.evaluation_revocation.clone());
    let reader = ws.metadata.session_reader();
    drop(sessions);
    drop(workspace);
    if let Some(handle) = &revocation {
        handle.close();
    }
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace
        .as_ref()
        .filter(|ws| Arc::ptr_eq(&reader, &ws.metadata.session_reader()))
        .ok_or(())?;
    let mut sessions = state.sessions.lock().unwrap();
    if sessions.get(id).map(|h| h.runtime.identity()) != before
        || state.session_pids.lock().unwrap().contains_key(id)
        || sessions
            .get(id)
            .is_some_and(|h| resume_handle_conflicts(h, true, false))
    {
        return Err(());
    }
    // SQL resume already holds its own reservation and checks `transfer_blocked`
    // in `admit_resume` without reading JSON ownership records; root and
    // directory claims apply to both storage modes.
    let org = &ws.metadata.organization;
    let binding = replacement.info.worktree_binding.as_ref();
    if (ws.metadata.session_storage() == SessionStorage::LegacyJson && org.pending(id))
        || !org.permits_directory(&replacement.info.cwd, id)
        || binding.is_some_and(|entry| !org.permits_root(&entry.root, id))
    {
        return Err(());
    }
    replacement.runtime.bind_workspace_lease(ws.lease.as_ref());
    replacement.runtime.bind_output_recency_store(reader);
    replacement.resume_in_progress = true;
    let generation = replacement.runtime.run_generation();
    let previous_handle = sessions.insert(id.to_string(), replacement);
    Ok(ResumeAdmission {
        state: state.clone(),
        id: id.to_string(),
        generation,
        previous_handle,
        rollback: None,
        committed: false,
    })
}

struct PreparedResumeLaunch {
    meta: metadata::SessionMetadata,
    command: harness::CommandSpec,
    strategy: harness::ResumeStrategy,
    capacity_check_pending: bool,
    active_work_hook: bool,
    resume_root: std::path::PathBuf,
    managed_worktree_root: Option<String>,
}

struct CodexResumePreflight {
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    root_path: std::path::PathBuf,
    native_session_id: String,
}

enum ResumePreparation {
    Ready {
        expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
        prepared: Box<PreparedResumeLaunch>,
    },
    NeedsCodexPreflight(CodexResumePreflight),
}

/// The record a resume plans from. `saved` carries it for a SQL workspace.
fn resume_record(
    ws: &WorkspaceState,
    id: &str,
    saved: Option<&SavedSession>,
) -> Result<metadata::SessionMetadata, SessionError> {
    match saved {
        Some(saved) if saved.belongs_to(ws) => Ok(saved.record.metadata.clone()),
        None if ws.metadata.sql_store().is_none() => {
            ws.metadata.read_session(id).ok_or(SessionError::NotFound)
        }
        _ => Err(SessionError::Conflict),
    }
}

/// Reads the store before any guard. `None` for a workspace with JSON files.
async fn saved_for_resume(
    state: &Arc<AppState>,
    id: &str,
) -> Result<Option<SavedSession>, SessionError> {
    match SessionApplication::new(state.clone()).sql_writes() {
        Some(writes) => SavedSession::read(&writes, id).await.map(Some),
        None => Ok(None),
    }
}

fn check_resume_lifecycle_state(
    state: &Arc<AppState>,
    ws: &WorkspaceState,
    id: &str,
    meta: &metadata::SessionMetadata,
    saved: Option<&SavedSession>,
) -> Result<Option<crate::runtime::session_runtime::RuntimeGeneration>, SessionError> {
    if saved.is_some_and(|saved| saved.transfer_blocked)
        || ws.metadata.organization.transfer_blocked(id)
    {
        return Err(SessionError::ConflictWithMessage(
            "Worktree transferred or launch interrupted. Check the successor before recovery.",
        ));
    }
    if ws.metadata.organization.pending(id) {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_ACTION_PENDING,
        ));
    }
    let is_archived = match saved {
        Some(saved) => saved.archived,
        None => {
            ws.metadata
                .organization
                .state(id, &meta.created_at, meta.lifecycle_phase == "ended", false)
                .map_err(|_| SessionError::Conflict)?
                .0
                == crate::session_archive::SessionState::Archived
        }
    };
    let sessions = state.sessions.lock().unwrap();
    let has_tracked_pid = state.session_pids.lock().unwrap().contains_key(id);
    let expected_generation = sessions
        .get(id)
        .map(|handle| handle.runtime.run_generation());
    let is_live = meta.lifecycle_phase != "ended"
        || has_tracked_pid
        || sessions.get(id).is_some_and(|handle| {
            resume_handle_conflicts(handle, meta.lifecycle_phase == "ended", has_tracked_pid)
        });
    if is_live {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_RUNNING,
        ));
    }
    if is_archived {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_ARCHIVED,
        ));
    }
    Ok(expected_generation)
}

fn prepare_resume_launch(
    ws: &WorkspaceState,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    meta: metadata::SessionMetadata,
    requested_strategy: Option<harness::ResumeStrategy>,
    codex_saved_session_exists: Option<bool>,
    saved: Option<&SavedSession>,
) -> Result<PreparedResumeLaunch, SessionError> {
    let managed_worktree = match saved {
        Some(saved) => saved.worktree.clone(),
        None => ws
            .metadata
            .organization
            .read(&meta.id, &meta.created_at)
            .map_err(|_| SessionError::Conflict)?
            .and_then(|record| record.managed_worktree),
    };
    let (managed_worktree_root, managed_worktree_hook_degraded) = if let Some(wt) = managed_worktree
    {
        if wt.cleanup_status == crate::session_archive::ManagedWorktreeCleanupStatus::Removed {
            return Err(SessionError::ConflictOwned(format!(
                "This session's managed worktree was removed on archive. Its Git branch \"{}\" is still preserved in the repository.",
                wt.branch
            )));
        }
        if !Path::new(&wt.root).is_dir() {
            return Err(SessionError::ConflictOwned(format!(
                "This session's managed worktree directory is missing on disk. Its Git branch \"{}\" is still preserved in the repository.",
                wt.branch
            )));
        }
        (Some(wt.root), wt.hook_note.is_some())
    } else {
        (None, false)
    };

    let session_harness_id = (!meta.harness.is_empty()).then_some(meta.harness.as_str());
    let harness = session_harness_id
        .and_then(|id| registry.get(id))
        .or_else(|| registry.get("generic-shell"))
        .expect("generic-shell builtin exists");
    let active_work_hook = harness.initial_work_hook_active() && !managed_worktree_hook_degraded;
    let ctx = crate::resume_diagnostics::ResumeContext::for_launch(
        false,
        false,
        Some(harness),
        session_harness_id,
        meta.resume.as_ref(),
        codex_saved_session_exists,
    );
    let strategy = crate::resume_diagnostics::validate_launch(&ctx, requested_strategy)?;
    let resume_cwd = managed_worktree_root.as_deref().unwrap_or(&meta.cwd);
    let command = harness
        .build_resume(
            strategy.clone(),
            resume_cwd,
            meta.resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            meta.repo_root.as_deref(),
            (!meta.model.is_empty()).then_some(meta.model.as_str()),
        )
        .ok_or(SessionError::BadRequest(
            crate::resume_diagnostics::REASON_NO_REMEMBERED_SESSION,
        ))?;
    Ok(PreparedResumeLaunch {
        meta,
        command,
        strategy,
        capacity_check_pending: !harness.capacity_patterns().is_empty(),
        active_work_hook,
        resume_root: ws.metadata.root_path(),
        managed_worktree_root,
    })
}

#[cfg(test)]
type ResumeProbeGate = (
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);

#[cfg(test)]
static RESUME_NATIVE_PROBE_GATES: std::sync::Mutex<Vec<ResumeProbeGate>> =
    std::sync::Mutex::new(Vec::new());

/// Pauses the next resume of `id` after its native-session probe returns and
/// before the workflow revalidates the session.
#[cfg(test)]
pub(crate) fn pause_resume_after_native_probe(
    id: &str,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (probed, probed_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release) = tokio::sync::oneshot::channel();
    RESUME_NATIVE_PROBE_GATES
        .lock()
        .unwrap()
        .push((id.to_string(), probed, release));
    (probed_rx, release_tx)
}

#[cfg(test)]
async fn wait_after_resume_native_probe(id: &str) {
    let gate = {
        let mut gates = RESUME_NATIVE_PROBE_GATES.lock().unwrap();
        gates
            .iter()
            .position(|(gate_id, _, _)| gate_id == id)
            .map(|index| gates.remove(index))
    };
    if let Some((_, probed, release)) = gate {
        let _ = probed.send(());
        let _ = release.await;
    }
}

fn plan_resume_preparation(
    state: &Arc<AppState>,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    id: &str,
    requested_strategy: Option<harness::ResumeStrategy>,
    saved: Option<&SavedSession>,
) -> Result<ResumePreparation, SessionError> {
    let ws_guard = state.workspace.lock().unwrap();
    let ws = ws_guard.as_ref().ok_or(SessionError::Conflict)?;
    let meta = resume_record(ws, id, saved)?;
    let expected_generation = check_resume_lifecycle_state(state, ws, id, &meta, saved)?;
    let codex_native_id = meta
        .resume
        .as_ref()
        .filter(|_| {
            meta.harness == "codex"
                && matches!(
                    requested_strategy,
                    None | Some(harness::ResumeStrategy::Exact)
                )
        })
        .and_then(|resume| {
            crate::resume_diagnostics::valid_native_session_id(resume.harness_session_id.as_deref())
        })
        .map(str::to_string);
    if let Some(native_session_id) = codex_native_id {
        return Ok(ResumePreparation::NeedsCodexPreflight(
            CodexResumePreflight {
                expected_generation,
                root_path: ws.metadata.root_path(),
                native_session_id,
            },
        ));
    }
    Ok(ResumePreparation::Ready {
        expected_generation,
        prepared: Box::new(prepare_resume_launch(
            ws,
            registry,
            meta,
            requested_strategy,
            None,
            saved,
        )?),
    })
}

async fn complete_codex_resume_preflight(
    state: &Arc<AppState>,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    id: &str,
    requested_strategy: Option<harness::ResumeStrategy>,
    preflight: CodexResumePreflight,
) -> Result<PreparedResumeLaunch, SessionError> {
    let probe_id = preflight.native_session_id.clone();
    let has_saved_session = tokio::task::spawn_blocking(move || {
        crate::codex_session_store::has_saved_session(&probe_id)
    })
    .await
    .map_err(|_| SessionError::Internal("application operation failed"))?;
    #[cfg(test)]
    wait_after_resume_native_probe(id).await;
    let saved = saved_for_resume(state, id).await?;
    let saved = saved.as_ref();
    let ws_guard = state.workspace.lock().unwrap();
    let ws = ws_guard.as_ref().ok_or(SessionError::Conflict)?;
    let meta = resume_record(ws, id, saved)?;
    if ws.metadata.root_path() != preflight.root_path
        || meta.harness != "codex"
        || meta
            .resume
            .as_ref()
            .and_then(|resume| resume.harness_session_id.as_deref())
            != Some(preflight.native_session_id.as_str())
    {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_CHANGED,
        ));
    }
    let rechecked_generation = check_resume_lifecycle_state(state, ws, id, &meta, saved)?;
    if rechecked_generation != preflight.expected_generation {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_CHANGED,
        ));
    }
    prepare_resume_launch(
        ws,
        registry,
        meta,
        requested_strategy,
        Some(has_saved_session),
        saved,
    )
}

async fn verify_opencode_exact_resume(
    state: &Arc<AppState>,
    id: &str,
    prepared: &PreparedResumeLaunch,
) -> Result<(), SessionError> {
    if prepared.meta.harness != "opencode" || prepared.strategy != harness::ResumeStrategy::Exact {
        return Ok(());
    }
    let native_id = prepared
        .meta
        .resume
        .as_ref()
        .and_then(|r| r.harness_session_id.as_deref())
        .ok_or(SessionError::BadRequest(
            "OpenCode session has no captured native ID",
        ))?;
    crate::opencode_session_store::verify_exact(&prepared.command, native_id)
        .await
        .map_err(SessionError::BadRequest)?;
    // The bounded external probe may yield; never adopt another workspace,
    // record, directory or native binding after it completes.
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
    if ws.metadata.sql_store().is_some() {
        // The admission repeats these checks on the record it replaces.
        return Ok(());
    }
    let current = ws
        .metadata
        .read_session(id)
        .ok_or(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_CHANGED,
        ))?;
    if ws.metadata.root_path() != prepared.resume_root
        || current.created_at != prepared.meta.created_at
        || current.harness != prepared.meta.harness
        || current.cwd != prepared.meta.cwd
        || current.resume != prepared.meta.resume
    {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_CHANGED,
        ));
    }
    Ok(())
}

fn build_resumed_session_info(
    id: &str,
    now: &str,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    prepared: &PreparedResumeLaunch,
    resumed_memory: &Option<harness::ResumeMemory>,
) -> SessionInfo {
    let meta = &prepared.meta;
    SessionInfo {
        worktree_binding: meta.worktree_binding.clone(),
        git_context_source: None,
        organization: Default::default(),
        provenance: Default::default(),
        id: id.to_string(),
        label: meta.label.clone(),
        harness_id: (!meta.harness.is_empty()).then(|| meta.harness.clone()),
        model_provider_id: meta.provider_id.clone(),
        model_id: (!meta.model.is_empty()).then(|| meta.model.clone()),
        harness: (!meta.harness.is_empty()).then(|| meta.harness.clone()),
        model: (!meta.model.is_empty()).then(|| meta.model.clone()),
        work_phase: meta.work_phase.clone(),
        lifecycle_phase: "creating".into(),
        lifecycle: "creating".into(),
        attention: None,
        attention_reason: None,
        status: "creating".into(),
        connectivity: Some(connectivity_for_status("creating").into()),
        terminal_outcome: terminal_outcome_for_status("creating"),
        startup_failure: None,
        cwd: prepared.command.cwd.clone(),
        created_at: meta.created_at.clone(),
        last_activity_at: Some(now.to_string()),
        last_output_at: None,
        // The frozen final state belongs to the previous run; a resumed session
        // is live again and must not resurface it as attention.
        final_observed_status: None,
        observed_status: None,
        summary: meta.summary.clone(),
        next_action: meta.next_action.clone(),
        needs_user_input: None,
        detected_question: None,
        suggested_options: None,
        blocker_description: None,
        failed_command: None,
        failed_test: None,
        capacity_hints: None,
        at_usage_limit: None,
        capacity_check_pending: prepared.capacity_check_pending.then_some(true),
        usage_limit_reset_hint: None,
        usage_limit_inherited: None,
        usage_limit_latched_at: None,
        usage_limit_evidence: None,
        metadata_source: Some("process".into()),
        metadata_confidence: Some(1.0),
        repo_root: meta.repo_root.clone(),
        branch: meta.branch.clone(),
        dirty: meta.dirty,
        changed_files: meta.changed_files,
        line_changes: None,
        is_worktree: meta.is_worktree,
        conflict_warning: None,
        recommendation: None,
        peon_last_inference: None,
        peon_diagnostics: None,
        next_prompt_enabled: None,
        prompt_suggestion: None,
        memory_state: MemoryState::Live,
        resume_strategy: prepared.strategy.clone(),
        resume: resumed_memory.clone(),
        resume_options: crate::resume_diagnostics::derive_assessment(
            &crate::resume_diagnostics::ResumeContext::for_launch(
                true,
                false,
                (!meta.harness.is_empty())
                    .then(|| registry.get(&meta.harness))
                    .flatten()
                    .or_else(|| registry.get("generic-shell")),
                (!meta.harness.is_empty()).then_some(meta.harness.as_str()),
                resumed_memory.as_ref(),
                None,
            ),
        )
        .options,
        resumed_from: meta.resumed_from.clone(),
        continuation_lineage: meta.continuation_lineage.clone(),
        has_openable_plan: None,
        plan_documents: None,
        auto_archive_warning: None,
        provider: meta.provider_label.clone(),
        provider_model: meta.provider_model.clone(),
        provider_state: meta.provider_state.clone(),
    }
}

fn build_resumed_session_runtime(
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    prepared: &PreparedResumeLaunch,
    resume_native_session_id: Option<&String>,
    terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
) -> (
    crate::runtime::session_runtime::SessionRuntime,
    tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
) {
    let (mut runtime, control_rx) = crate::runtime::session_runtime::SessionRuntime::live(
        crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
        crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
    );
    runtime.managed_worktree_root = prepared.managed_worktree_root.clone();
    runtime.terminal_color = crate::runtime::terminal_color::resolve_launch(
        terminal_color,
        Some(prepared.meta.harness.as_str()),
        &prepared.command,
    );
    if let Some(harness) = registry.get(&prepared.meta.harness) {
        runtime.claude_command_digest = crate::http::quota_handlers::claude_launch_command_digest(
            harness,
            &prepared.command.program,
        );
        let model = (!prepared.meta.model.is_empty()).then_some(prepared.meta.model.as_str());
        let status_intent = match (&prepared.strategy, resume_native_session_id) {
            (crate::harness::ResumeStrategy::Exact, Some(native_id)) => Some(
                crate::runtime::terminal_status_launch::LaunchIntent::ExactResume(
                    native_id.as_str(),
                ),
            ),
            (crate::harness::ResumeStrategy::LatestCwd, None) => {
                Some(crate::runtime::terminal_status_launch::LaunchIntent::ContinueResume)
            }
            _ => None,
        };
        runtime.terminal_status_request = status_intent.and_then(|intent| {
            crate::runtime::terminal_status_launch::LaunchRequest::new(
                harness,
                &prepared.command,
                model,
                intent,
            )
        });
        if prepared.strategy == crate::harness::ResumeStrategy::Exact {
            if let Some(native_id) = resume_native_session_id {
                if prepared.managed_worktree_root.is_none() {
                    let enabled = harness
                        .integration_launch_enabled(Some(&prepared.resume_root))
                        .unwrap_or(false);
                    runtime.worktree_instruction_request =
                        crate::runtime::worktree_instructions::LaunchRequest::new(
                            harness,
                            crate::runtime::worktree_instructions::InstructionIntent::ExactResume(
                                native_id.clone(),
                            ),
                            enabled,
                            &prepared.command,
                            model,
                        );
                }
            }
        }
    }
    (runtime, control_rx)
}

fn persist_resumed_session_metadata(
    state: &Arc<AppState>,
    id: &str,
    now: &str,
    prepared: &PreparedResumeLaunch,
    info: &SessionInfo,
    admission: &mut ResumeAdmission,
) -> Result<(), SessionError> {
    let ws_guard = state.workspace.lock().unwrap();
    let Some(ref ws) = *ws_guard else {
        return Ok(());
    };
    admission.arm_rollback(
        ws.path.clone(),
        prepared.meta.clone(),
        ws.metadata.read_terminal_size(id),
    );
    // Drop any recorded terminal-size sidecar from the prior run before the
    // resumed runtime starts. If the daemon exits before the resumed run
    // reaches another terminal-status transition there is no in-memory
    // handle to overwrite the size, so leaving the prior grid in place
    // would replay the new run's output against a stale grid. Clearing
    // falls back to documented fit-to-container replay for that case.
    ws.metadata.clear_terminal_size(id);
    ws.metadata
        .mutate_session(id, WriteScope::ATTENTION, |stored_meta| {
            metadata::lifecycle_mutations::LifecycleMutation::Resume {
                exact: prepared.strategy == harness::ResumeStrategy::Exact,
                resume: info.resume.clone(),
                resume_options: info.resume_options.clone(),
                resumed_from: prepared.meta.resumed_from.clone(),
                timestamp: now.to_string(),
            }
            .apply(stored_meta);
            Ok(())
        })
        .map(|_| ())
        .map_err(|_| SessionError::Internal("resume metadata write failed"))
}

struct ResumedRuntimeLaunch {
    state: Arc<AppState>,
    id: String,
    harness_id: String,
    command: harness::CommandSpec,
    resume_native_session_id: Option<String>,
    managed_worktree_root: Option<String>,
    control_rx: tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    output_tx: tokio::sync::broadcast::Sender<crate::runtime::session_runtime::RuntimeEvent>,
    kill_tx: tokio::sync::watch::Sender<bool>,
    admission: ResumeAdmission,
}

async fn launch_resumed_runtime(launch: ResumedRuntimeLaunch) -> Result<(), SessionError> {
    let ResumedRuntimeLaunch {
        state: startup_state,
        id: startup_id,
        harness_id: startup_harness_id,
        command,
        resume_native_session_id,
        managed_worktree_root: startup_managed_root,
        control_rx,
        output_tx,
        kill_tx,
        admission,
    } = launch;
    let run_generation = admission.generation();
    let startup_executable = command.program.clone();
    let runtime_future = crate::runtime::session_runtime::start_session_runtime(
        startup_state.clone(),
        crate::runtime::session_runtime::SessionRuntimeLaunch {
            id: startup_id.clone(),
            command,
            initial_prompt: None,
            control_rx,
            output_tx,
            kill_rx: kill_tx.subscribe(),
            initial_size: PtySize {
                rows: crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                cols: crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                pixel_width: 0,
                pixel_height: 0,
            },
        },
    );
    let startup_task = tokio::spawn(async move {
        let operation_state = startup_state.clone();
        let operation_id = startup_id.clone();
        let start_result = tokio::spawn(async move {
            match prepare_prompt_authority_generation(
                &operation_state,
                &operation_id,
                Some(&startup_harness_id),
                &startup_executable,
                resume_native_session_id.as_deref(),
                startup_managed_root.as_deref().map(Path::new),
            ) {
                Ok(()) => runtime_future.await,
                Err(error) => {
                    drop(runtime_future);
                    Err(error.into())
                }
            }
        })
        .await
        .unwrap_or_else(|error| {
            Err(format!("resumed runtime startup task failed: {error}").into())
        });
        admission.commit();
        match start_result {
            Ok(()) => Ok(()),
            Err(error) => {
                tracing::error!(session_id = %startup_id, %error, "failed to start resumed session runtime");
                Err(publish_startup_failure(
                    startup_state,
                    startup_id,
                    run_generation,
                    error,
                    crate::startup_failure::StartupOperation::Resume,
                )
                .await)
            }
        }
    });
    match startup_task.await {
        Ok(result) => result,
        Err(_) => Err(SessionError::Internal("application operation failed")),
    }
}

async fn resume_session_workflow(
    state: Arc<AppState>,
    id: &str,
    requested_strategy: Option<harness::ResumeStrategy>,
    terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
) -> Result<SessionInfo, crate::session_application::SessionError> {
    let id = id.to_string();
    let now = iso_now();
    let registry = state
        .harness_catalog
        .read()
        .expect("harness catalog lock poisoned")
        .clone();
    let saved = saved_for_resume(&state, &id).await?;
    let plan = plan_resume_preparation(
        &state,
        &registry,
        &id,
        requested_strategy.clone(),
        saved.as_ref(),
    )?;
    let (expected_generation, prepared) = match plan {
        ResumePreparation::Ready {
            expected_generation,
            prepared,
        } => (expected_generation, *prepared),
        ResumePreparation::NeedsCodexPreflight(preflight) => {
            let expected_generation = preflight.expected_generation;
            let prepared = complete_codex_resume_preflight(
                &state,
                &registry,
                &id,
                requested_strategy,
                preflight,
            )
            .await?;
            (expected_generation, prepared)
        }
    };

    verify_opencode_exact_resume(&state, &id, &prepared).await?;

    // A non-exact resume starts a fresh native conversation binding, just as a
    // new launch does. Retain the previous metadata only for admission rollback.
    let mut resumed_memory = prepared.meta.resume.clone();
    if let Some(memory) = resumed_memory
        .as_mut()
        .filter(|_| prepared.strategy != harness::ResumeStrategy::Exact)
    {
        memory.harness_session_id = None;
        memory.last_seen_at = None;
    }
    let resume_native_session_id = resumed_memory
        .as_ref()
        .and_then(|resume| resume.harness_session_id.clone());

    let (kill_tx, _kill_rx) = tokio::sync::watch::channel(false);
    let info = build_resumed_session_info(&id, &now, &registry, &prepared, &resumed_memory);
    let (runtime, control_rx) = build_resumed_session_runtime(
        &registry,
        &prepared,
        resume_native_session_id.as_ref(),
        terminal_color,
    );
    let output_tx = runtime.output_tx.clone();

    let replacement = SessionHandle {
        info: info.clone(),
        active_work_hook: prepared.active_work_hook,
        kill_tx: kill_tx.clone(),
        output_buffer: peon::RingBuffer::new(state.peon.config.max_lines),
        scan_buf: String::new(),
        pending_work_signal: None,
        runtime,
        terminal_attached: false,
        resume_in_progress: false,
        capacity: crate::capacity_state::CapacityState::pending(prepared.capacity_check_pending),
    };
    let admission = if let Some(saved) = saved {
        sql_lifecycle::admit_resume(
            &state,
            &saved,
            &now,
            &prepared,
            replacement,
            expected_generation,
        )
        .await?
    } else {
        let mut admission = try_install_claimed_resume_handle(
            &state,
            &id,
            replacement,
            prepared.meta.lifecycle_phase == "ended",
            expected_generation,
        )
        .map_err(|()| SessionError::Conflict)?;
        persist_resumed_session_metadata(&state, &id, &now, &prepared, &info, &mut admission)?;
        admission
    };

    launch_resumed_runtime(ResumedRuntimeLaunch {
        state: state.clone(),
        id: id.clone(),
        harness_id: prepared.meta.harness,
        command: prepared.command,
        resume_native_session_id,
        managed_worktree_root: prepared.managed_worktree_root,
        control_rx,
        output_tx,
        kill_tx,
        admission,
    })
    .await?;

    let mut info = state
        .sessions
        .lock()
        .unwrap()
        .get(&id)
        .map(|handle| handle.info.clone())
        .expect("resumed session remains registered");
    crate::session_projection::SessionProjection::new(state.clone())
        .project_started(&mut info)
        .await;

    if let Some(ref ws) = *state.workspace.lock().unwrap() {
        ws.metadata.append_event(
            &id,
            &metadata::Event {
                event_type: "session.resumed".into(),
                timestamp: now,
                status: "running".into(),
                observed_status: None,
                confidence: None,
                summary: None,
                source: None,
                recommendation_id: None,
            },
        );
    }

    info.next_prompt_enabled = state.peon.config.enabled.then_some(true);
    Ok(info)
}

pub(crate) struct ResolvedSessionLaunch {
    pub(crate) session_harness_id: Option<String>,
    pub(crate) active_work_hook: bool,
    pub(crate) model: Option<String>,
    pub(crate) command: harness::CommandSpec,
    pub(crate) provider_id: Option<String>,
    pub(crate) provider_label: Option<String>,
}

impl ResolvedSessionLaunch {
    fn prepare_initial_prompt(&mut self, prompt: Option<String>) -> Option<String> {
        if self.session_harness_id.as_deref() == Some("antigravity")
            && crate::runtime::terminal_status_launch::is_stock_antigravity_launch_command(
                &self.command,
                self.model.as_deref(),
            )
        {
            if let Some(prompt) = prompt.filter(|text| !text.trim().is_empty()) {
                // Let Antigravity submit the first turn when its TUI is ready.
                self.command
                    .args
                    .push(format!("--prompt-interactive={prompt}"));
            }
            return None;
        }
        prompt
    }
}

fn prepare_prompt_authority_generation(
    state: &Arc<AppState>,
    session_id: &str,
    harness_id: Option<&str>,
    executable: &str,
    resume_native_session_id: Option<&str>,
    target_dir: Option<&Path>,
) -> Result<(), String> {
    let Some(harness_id) = harness_id.filter(|id| matches!(*id, "claude-code" | "copilot")) else {
        crate::runtime::prompt_authority::registry().remove(session_id);
        return Ok(());
    };
    let _projection =
        state.lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
    // Match terminal-input callbacks' projection-then-transition ordering.
    let _transition = state.prompt_transition_lock.lock().unwrap();
    let app =
        crate::harness_integration_application::HarnessIntegrationApplication::new(state.clone());
    let ready = match target_dir {
        Some(dir) => app.prompt_attention_launch_ready_in(harness_id, executable, dir),
        None => app.prompt_attention_launch_ready(harness_id, executable),
    };
    if !ready {
        crate::runtime::prompt_authority::registry().remove(session_id);
        return Ok(());
    }
    let generation = crate::runtime::terminal_runtime::new_workflow_report_token()
        .map_err(|_| "failed to generate a secure prompt hook launch generation".to_string())?;
    crate::runtime::prompt_authority::registry().issue_with_native_id(
        session_id,
        harness_id,
        &generation,
        resume_native_session_id,
    );
    if harness_id == "claude-code"
        && crate::harness_integration_application::native_claude_launch_ready(
            state, executable, target_dir,
        )
    {
        crate::runtime::prompt_authority::registry().request_native(session_id, &generation);
    }
    Ok(())
}

pub(crate) fn resolve_session_launch(
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    command: &CreateSessionCommand,
    cwd: String,
) -> ResolvedSessionLaunch {
    let requested_id = command.harness_id.as_deref();
    let harness = requested_id
        .and_then(|id| registry.get(id))
        .filter(|harness| !harness.definition.retired)
        .or_else(|| registry.get("generic-shell"))
        .expect("generic-shell builtin exists");
    let model = command
        .model
        .clone()
        .or_else(|| harness.definition.default_model.clone());
    ResolvedSessionLaunch {
        session_harness_id: Some(harness.definition.id.clone()),
        active_work_hook: harness.initial_work_hook_active(),
        command: harness.build_launch(&cwd, model.as_deref()),
        provider_id: None,
        provider_label: None,
        model,
    }
}

fn apply_session_effort(
    launch: &mut ResolvedSessionLaunch,
    effort: Option<&str>,
    options: &[crate::providers::ProviderModelOption],
) -> Result<(), SessionError> {
    let Some(effort) = effort else {
        return Ok(());
    };
    if launch.session_harness_id.as_deref() != Some("codex")
        || !options.iter().any(|option| {
            Some(option.id.as_str()) == launch.model.as_deref()
                && option
                    .reasoning_efforts
                    .iter()
                    .any(|supported| supported.id == effort)
        })
    {
        return Err(SessionError::BadRequest(
            "Reasoning effort is not supported for the selected coding tool/model.",
        ));
    }
    launch.command.args.extend([
        "--config".into(),
        format!(
            "model_reasoning_effort={}",
            serde_json::to_string(effort).expect("string serialization")
        ),
    ]);
    Ok(())
}

struct CreateWorkspaceContext {
    transfer: Option<(worktree_transfer::Request, worktree_transfer::Ownership)>,
    predecessor_created_at: Option<String>,
    adoption: Option<Weak<WorkspaceIdentity>>,
    cwd: String,
    parent_path: PathBuf,
    metadata_root: PathBuf,
    reader: Arc<metadata::session_reader::SessionReader>,
    lease: Option<Arc<WorkspaceLease>>,
}

struct ValidatedCreateImages {
    route: Option<crate::image_context::ImageDelivery>,
    images: Vec<crate::image_context::ValidatedImage>,
}

struct StagedCreateImages {
    route: Option<crate::image_context::ImageDelivery>,
    // Declared before `namespace` so an unaccepted bundle drops before its
    // Windows metadata-root lease on cancellation or error.
    bundle: Option<crate::image_context::ImageBundle>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    namespace: Option<(Vec<std::fs::File>, Option<Arc<WorkspaceLease>>)>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    record_directory: Option<std::fs::File>,
}

struct StartupManagedRollback {
    parent_ws: PathBuf,
    record: crate::session_archive::ManagedWorktreeRecord,
    base_oid: String,
    org_store: Arc<crate::session_archive::OrganizationStore>,
    created_at: String,
    /// Set when the workspace keeps its sessions in SQLite.
    writes: Option<Arc<sql_writes::SessionWrites>>,
}

struct CreatedRuntimeStartup {
    transfer_store: Option<Arc<crate::session_archive::OrganizationStore>>,
    transfer_writes: Option<Arc<sql_writes::SessionWrites>>,
    state: Arc<AppState>,
    id: String,
    harness_id: Option<String>,
    command: harness::CommandSpec,
    runtime_initial_prompt: Option<String>,
    managed_worktree_root: Option<String>,
    control_rx: tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    output_tx: tokio::sync::broadcast::Sender<crate::runtime::session_runtime::RuntimeEvent>,
    kill_tx: tokio::sync::watch::Sender<bool>,
    run_generation: crate::runtime::session_runtime::RuntimeGeneration,
    startup_managed_rollback: Option<StartupManagedRollback>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    image_bundle: Option<crate::image_context::ImageBundle>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    image_route: Option<crate::image_context::ImageDelivery>,
}

struct AdmittedCreatedSession {
    original: Option<research_bridge::OriginalSession>,
    info: SessionInfo,
    initial_prompt: Option<String>,
    initial_prompt_label: Option<String>,
    startup: CreatedRuntimeStartup,
}

struct CreateAdmissionInputs<'a> {
    state: &'a Arc<AppState>,
    id: &'a str,
    reservation: Option<research_bridge::ResearchReservation>,
    workspace_ctx: &'a CreateWorkspaceContext,
    cwd: String,
    session_harness: Option<&'a crate::harness::registry::ResolvedHarness>,
    resolved_launch: ResolvedSessionLaunch,
    validated_images: ValidatedCreateImages,
    integration_enabled: bool,
    provisioned_worktree: Option<&'a crate::managed_worktree::ProvisionedWorktree>,
    req_prompt: Option<String>,
    continuation_lineage: Option<metadata::ContinuationLineage>,
    terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
    kill_tx: tokio::sync::watch::Sender<bool>,
}

struct CreatedRecordInputs<'a> {
    id: &'a str,
    created_at: &'a str,
    info: &'a SessionInfo,
    resolved_launch: &'a ResolvedSessionLaunch,
    initial_prompt_label: Option<&'a String>,
    initial_worktree_binding: Option<&'a crate::session_location::WorktreeBinding>,
    meta_git_ctx: &'a git::GitContext,
    managed_record: Option<&'a crate::session_archive::ManagedWorktreeRecord>,
}

fn option_lease_ptr_eq(a: &Option<Arc<WorkspaceLease>>, b: &Option<Arc<WorkspaceLease>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(old), Some(current)) => Arc::ptr_eq(old, current),
        _ => false,
    }
}

// Read SQL outside the workspace lock, then check the store identity under it.
async fn saved_predecessor(
    state: &Arc<AppState>,
    lineage: Option<&metadata::ContinuationLineage>,
) -> Result<Option<SavedSession>, SessionError> {
    let Some(source) = lineage else {
        return Ok(None);
    };
    match saved_for_resume(state, &source.predecessor_session_id).await {
        Err(SessionError::NotFound) => Ok(None),
        result => result,
    }
}

// Ordinary lineage is context, never permission to take a worktree. Check
// both records because older managed sessions may lack a binding. Keep
// detached lineage (no local predecessor) compatible with existing clients.
fn ordinary_predecessor(
    ws: &WorkspaceState,
    lineage: &metadata::ContinuationLineage,
    saved: Option<&SavedSession>,
) -> Result<Option<String>, SessionError> {
    let id = &lineage.predecessor_session_id;
    if ws.metadata.session_storage() == SessionStorage::ActivatedSql {
        let Some(saved) = saved else {
            return Ok(None);
        };
        let meta = &saved.record.metadata;
        if !saved.belongs_to(ws)
            || meta.id != *id
            || meta.worktree_binding.is_some()
            || saved.worktree.is_some()
        {
            return Err(SessionError::Conflict);
        }
        return Ok(Some(meta.created_at.clone()));
    }
    if !crate::session_archive::is_valid_session_id(id) {
        // Detached IDs outside the local namespace must never become paths.
        return Ok(None);
    }
    let Some(record) = ws
        .metadata
        .try_read_revisioned_session(id)
        .map_err(|_| SessionError::Conflict)?
    else {
        return Ok(None);
    };
    let meta = record.metadata;
    if meta.id != *id
        || meta.worktree_binding.is_some()
        || ws
            .metadata
            .organization
            .read(id, &meta.created_at)
            .map_err(|_| SessionError::Conflict)?
            .is_some_and(|entry| entry.managed_worktree.is_some())
    {
        return Err(SessionError::ConflictWithMessage(
            "Ordinary continuation cannot transfer worktree ownership",
        ));
    }
    Ok(Some(meta.created_at))
}

async fn snapshot_create_workspace(
    state: &Arc<AppState>,
    lineage: Option<&metadata::ContinuationLineage>,
) -> Result<CreateWorkspaceContext, SessionError> {
    let saved = saved_predecessor(state, lineage).await?;
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
    let cwd = ws.path.display().to_string();
    if !ws.metadata.organization.permits_directory(&cwd, "") {
        return Err(SessionError::Conflict);
    }
    Ok(CreateWorkspaceContext {
        transfer: None,
        predecessor_created_at: match lineage {
            Some(source) => ordinary_predecessor(ws, source, saved.as_ref())?,
            None => None,
        },
        adoption: ws.adopted_identity.as_ref().map(Arc::downgrade),
        parent_path: PathBuf::from(&cwd),
        cwd,
        metadata_root: ws.metadata.root_path(),
        reader: ws.metadata.session_reader(),
        lease: ws.lease.clone(),
    })
}

fn resolve_create_worktree_base_ref(
    req: &CreateSessionCommand,
    workspace_cwd: &str,
) -> Result<Option<String>, SessionError> {
    let wants_new_worktree = req.worktree_mode == Some(WorktreeMode::New);
    if !wants_new_worktree {
        if req.base_ref.is_some() {
            return Err(SessionError::BadRequest(
                "baseRef is only valid when worktreeMode is \"new\".",
            ));
        }
        return Ok(None);
    }
    if req.expected_workspace_path.as_deref() != Some(workspace_cwd) {
        return Err(SessionError::Conflict);
    }
    let base_ref = req
        .base_ref
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SessionError::BadRequest(
            "Select a base branch for the new worktree.",
        ))?;
    Ok(Some(base_ref.to_owned()))
}

async fn resolve_create_session_launch(
    state: &Arc<AppState>,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    req: &CreateSessionCommand,
    cwd: String,
) -> Result<ResolvedSessionLaunch, SessionError> {
    if req.harness_id.as_deref().is_some_and(|id| {
        registry
            .get(id)
            .is_some_and(|harness| harness.definition.retired)
    }) {
        return Err(SessionError::BadRequest(
            "The selected coding tool is retired and cannot start new sessions.",
        ));
    }
    let mut resolved_launch = resolve_session_launch(registry, req, cwd);
    if req.reasoning_effort.is_some() {
        if req.harness_id.as_deref() != Some("codex") || req.model.is_none() {
            return Err(SessionError::BadRequest(
                "Choose a supported coding tool and an explicit model for reasoning effort.",
            ));
        }
        let providers = state.providers.clone();
        let executable = resolved_launch.command.program.clone();
        let options = tokio::task::spawn_blocking(move || {
            providers.discover_codex_session_models(&executable)
        })
        .await
        .map_err(|_| SessionError::Internal("Reasoning effort discovery failed"))?
        .map_err(|_| {
            SessionError::BadRequest(
                "Cannot verify reasoning effort. Retry discovery or select tool default.",
            )
        })?;
        apply_session_effort(
            &mut resolved_launch,
            req.reasoning_effort.as_deref(),
            &options,
        )?;
    }
    Ok(resolved_launch)
}

async fn validate_create_session_images(
    req: &mut CreateSessionCommand,
    cwd: &str,
    metadata_root: &Path,
    session_harness: Option<&crate::harness::registry::ResolvedHarness>,
    #[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(unused_variables))]
    resolved_launch: &mut ResolvedSessionLaunch,
) -> Result<ValidatedCreateImages, SessionError> {
    if req.initial_images.is_empty() {
        return Ok(ValidatedCreateImages {
            route: None,
            images: Vec::new(),
        });
    }
    if req.expected_workspace_path.as_deref() != Some(cwd) {
        return Err(SessionError::Conflict);
    }
    let route = crate::image_context::delivery_for_harness(session_harness, Some(metadata_root))
        .await
        .ok_or(SessionError::BadRequest(
            "Image context is not verified for this coding tool/version/platform. Choose a supported tool or remove the images.",
        ))?;
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        resolved_launch.command.program = route.program().to_owned();
    }
    let image_inputs = std::mem::take(&mut req.initial_images);
    let image_prompt = req.initial_prompt.clone().unwrap_or_default();
    let images = tokio::task::spawn_blocking(move || {
        crate::image_context::validate(&image_inputs, &image_prompt)
    })
    .await
    .map_err(|_| SessionError::Internal("Image validation failed"))?
    .map_err(SessionError::BadRequest)?;
    Ok(ValidatedCreateImages {
        route: Some(route),
        images,
    })
}

async fn apply_create_launch_integration(
    registry: &Arc<crate::harness::registry::ResolvedHarnessRegistry>,
    session_harness: Option<&crate::harness::registry::ResolvedHarness>,
    metadata_root: &Path,
    command: &mut harness::CommandSpec,
) -> bool {
    let Some(harness) = session_harness else {
        return false;
    };
    let metadata_root = metadata_root.to_path_buf();
    let harness_id = harness.definition.id.clone();
    let registry = Arc::clone(registry);
    let integration_enabled = match tokio::task::spawn_blocking(move || {
        registry.get(&harness_id).map_or(Ok(false), |harness| {
            harness.integration_launch_enabled(Some(&metadata_root))
        })
    })
    .await
    {
        Ok(Ok(enabled)) => enabled,
        Ok(Err(error)) => {
            tracing::warn!(
                code = error.code(),
                "harness launch integration state was ignored"
            );
            false
        }
        Err(error) => {
            tracing::warn!(%error, "harness launch integration state task failed");
            false
        }
    };
    let reporter = crate::harness::integration::default_reporter_path();
    if let Err(error) =
        harness.augment_launch_for_integration(command, integration_enabled, reporter.as_deref())
    {
        tracing::warn!(
            code = error.code(),
            "harness launch integration was not applied"
        );
    }
    integration_enabled
}

async fn rollback_provisioned_worktree_if_present(
    parent_ws: &Path,
    provisioned: Option<&crate::managed_worktree::ProvisionedWorktree>,
) {
    if let Some(provisioned) = provisioned {
        let _ = crate::managed_worktree::rollback_unused_worktree(
            parent_ws,
            &provisioned.record,
            &provisioned.base_oid,
        )
        .await;
    }
}

async fn reconcile_provisioned_worktree_hooks(
    state: &Arc<AppState>,
    parent_ws: &Path,
    session_harness: Option<&crate::harness::registry::ResolvedHarness>,
    resolved_launch: &mut ResolvedSessionLaunch,
    record: &mut crate::session_archive::ManagedWorktreeRecord,
) -> Result<(), SessionError> {
    let (Some(binding), Some(harness_id_str)) = (
        session_harness.and_then(|h| h.definition.integration.clone()),
        resolved_launch.session_harness_id.clone(),
    ) else {
        return Ok(());
    };
    let enabled_in_parent = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .filter(|ws| ws.path == parent_ws)
        .and_then(|ws| ws.metadata.read_workspace_memory())
        .is_some_and(|memory| {
            memory
                .active_harness_ids
                .iter()
                .any(|id| id == &harness_id_str)
        });
    if !enabled_in_parent {
        return Ok(());
    }
    let (Some(home), Ok(reporter_assets)) = (
        crate::workspace_runtime::worktree_and_reporter_home(),
        crate::harness_integration_application::reporter_assets(),
    ) else {
        return Ok(());
    };
    let parent_ws_owned = parent_ws.to_path_buf();
    let wt_path_owned = PathBuf::from(&record.root);
    let orkworks_root = home.join(".orkworks");
    let outcome = tokio::task::spawn_blocking(move || {
        crate::managed_worktree::reconcile_worktree_hooks(
            &parent_ws_owned,
            &wt_path_owned,
            &binding,
            true,
            &orkworks_root,
            &reporter_assets,
        )
    })
    .await
    .map_err(|_| SessionError::Internal("Hook reconciliation task failed"))?
    .map_err(|err| SessionError::BadRequestOwned(err.to_string()))?;
    if outcome.hook_note.is_some() {
        // Worktree hooks degraded to terminal fallback; re-enable
        // PTY-inferred working/idle transitions for this launch.
        resolved_launch.active_work_hook = false;
    }
    for file in outcome.managed_hook_files {
        record
            .managed_hook_files
            .retain(|old| old.relative_path != file.relative_path);
        record.managed_hook_files.push(file);
    }
    record.hook_note = outcome.hook_note;
    Ok(())
}

async fn provision_create_session_worktree(
    state: &Arc<AppState>,
    parent_ws: &Path,
    base_ref: &str,
    initial_prompt: Option<&str>,
    session_harness: Option<&crate::harness::registry::ResolvedHarness>,
    resolved_launch: &mut ResolvedSessionLaunch,
) -> Result<crate::managed_worktree::ProvisionedWorktree, SessionError> {
    let mut provisioned =
        crate::managed_worktree::provision_managed_worktree(parent_ws, base_ref, initial_prompt)
            .await
            .map_err(|err| SessionError::BadRequestOwned(err.to_string()))?;
    if let Err(err) = reconcile_provisioned_worktree_hooks(
        state,
        parent_ws,
        session_harness,
        resolved_launch,
        &mut provisioned.record,
    )
    .await
    {
        rollback_provisioned_worktree_if_present(parent_ws, Some(&provisioned)).await;
        return Err(err);
    }
    resolved_launch.command.cwd = provisioned.record.root.clone();
    Ok(provisioned)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn pin_create_windows_image_namespace(
    state: &Arc<AppState>,
    metadata_root: &Path,
) -> Result<(Vec<std::fs::File>, Option<Arc<WorkspaceLease>>), SessionError> {
    let workspace = state.workspace.lock().unwrap();
    let Some(ws) = workspace
        .as_ref()
        .filter(|ws| ws.metadata.root_path().as_path() == metadata_root)
    else {
        return Err(SessionError::Conflict);
    };
    let root = ws.metadata.root_path();
    let lease = ws.lease.clone();
    let namespace =
        crate::workspace_runtime::pin_metadata_root(&root, lease.as_deref()).map_err(|error| {
            tracing::warn!(%error, "Image context admission lost its workspace binding");
            SessionError::Conflict
        })?;
    Ok((namespace, lease))
}

async fn stage_create_image_context(
    #[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(unused_variables))] state: &Arc<
        AppState,
    >,
    id: &str,
    metadata_root: &Path,
    validated: ValidatedCreateImages,
) -> Result<StagedCreateImages, SessionError> {
    if validated.route.is_none() {
        return Ok(StagedCreateImages {
            route: None,
            bundle: None,
            #[cfg(all(windows, target_arch = "x86_64"))]
            namespace: None,
            #[cfg(all(windows, target_arch = "x86_64"))]
            record_directory: None,
        });
    }
    // Bind Windows image publication to the same leased directory used for
    // its creating record, even if the metadata path changed on disk.
    #[cfg(all(windows, target_arch = "x86_64"))]
    let image_namespace = Some(pin_create_windows_image_namespace(state, metadata_root)?);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let image_namespace = ();

    let root = metadata_root.to_path_buf();
    let image_id = id.to_string();
    let (bundle, namespace) = tokio::task::spawn_blocking(move || {
        let bundle =
            crate::image_context::ImageBundle::publish(&root, &image_id, validated.images)?;
        // A canceled request drops the unaccepted bundle before its lease.
        Ok::<_, std::io::Error>((bundle, image_namespace))
    })
    .await
    .map_err(|_| SessionError::Internal("Image storage failed"))?
    .map_err(|_| SessionError::Internal("Cannot store private image context. Please retry."))?;
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let () = namespace;

    #[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(unused_mut))]
    let mut staged = StagedCreateImages {
        route: validated.route,
        bundle: Some(bundle),
        #[cfg(all(windows, target_arch = "x86_64"))]
        namespace,
        #[cfg(all(windows, target_arch = "x86_64"))]
        record_directory: None,
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        staged.record_directory = Some(
            crate::workspace_runtime::pin_sessions_for_create(metadata_root).map_err(|error| {
                tracing::warn!(%error, "Image context session record directory unavailable");
                SessionError::Conflict
            })?,
        );
    }
    Ok(staged)
}

fn prepare_create_initial_prompt(
    req_prompt: Option<String>,
    resolved_launch: &mut ResolvedSessionLaunch,
    staged_images: &StagedCreateImages,
) -> Result<(Option<String>, Option<String>), SessionError> {
    if let (Some(route), Some(bundle)) =
        (staged_images.route.as_ref(), staged_images.bundle.as_ref())
    {
        // A prompt delivered through argv already has a native submission owner.
        let prompt = crate::image_context::apply_delivery(
            route,
            &mut resolved_launch.command,
            req_prompt.as_deref().unwrap_or_default(),
            bundle.paths(),
        )
        .map_err(SessionError::BadRequest)?;
        return Ok((Some(prompt), None));
    }
    let runtime_prompt = resolved_launch.prepare_initial_prompt(req_prompt.clone());
    Ok((req_prompt, runtime_prompt))
}

fn build_created_session_info(
    id: &str,
    now: &str,
    cwd: String,
    resolved_launch: &ResolvedSessionLaunch,
    git_ctx: &git::GitContext,
    worktree_binding: Option<crate::session_location::WorktreeBinding>,
    continuation_lineage: Option<metadata::ContinuationLineage>,
) -> SessionInfo {
    SessionInfo {
        worktree_binding,
        git_context_source: None,
        organization: Default::default(),
        provenance: Default::default(),
        id: id.to_string(),
        label: crate::session_types::placeholder_label(id),
        harness_id: resolved_launch.session_harness_id.clone(),
        model_provider_id: resolved_launch.provider_id.clone(),
        model_id: resolved_launch.model.clone(),
        harness: resolved_launch.session_harness_id.clone(),
        model: resolved_launch.model.clone(),
        work_phase: "unknown".into(),
        lifecycle_phase: "creating".into(),
        lifecycle: "creating".into(),
        attention: None,
        attention_reason: None,
        status: "creating".into(),
        connectivity: Some(connectivity_for_status("creating").into()),
        terminal_outcome: terminal_outcome_for_status("creating"),
        startup_failure: None,
        cwd,
        created_at: now.to_string(),
        last_activity_at: Some(now.to_string()),
        last_output_at: None,
        final_observed_status: None,
        observed_status: None,
        summary: None,
        next_action: None,
        needs_user_input: None,
        detected_question: None,
        suggested_options: None,
        blocker_description: None,
        failed_command: None,
        failed_test: None,
        capacity_hints: None,
        at_usage_limit: None,
        capacity_check_pending: None,
        usage_limit_reset_hint: None,
        usage_limit_inherited: None,
        usage_limit_latched_at: None,
        usage_limit_evidence: None,
        metadata_source: None,
        metadata_confidence: None,
        repo_root: git_ctx.repo_root.clone(),
        branch: git_ctx.branch.clone(),
        dirty: git_ctx
            .unavailable_reason
            .is_none()
            .then_some(git_ctx.dirty),
        changed_files: git_ctx
            .unavailable_reason
            .is_none()
            .then_some(git_ctx.changed_files),
        line_changes: git_ctx.line_changes,
        is_worktree: Some(git_ctx.is_worktree),
        conflict_warning: None,
        recommendation: None,
        peon_last_inference: None,
        peon_diagnostics: None,
        next_prompt_enabled: None,
        prompt_suggestion: None,
        memory_state: MemoryState::Live,
        resume_strategy: harness::ResumeStrategy::None,
        resume: Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some(now.to_string()),
        }),
        resume_options: vec![],
        resumed_from: None,
        continuation_lineage,
        has_openable_plan: None,
        plan_documents: None,
        auto_archive_warning: None,
        provider: resolved_launch.provider_label.clone(),
        provider_model: None,
        provider_state: None,
    }
}

fn build_created_session_runtime(
    terminal_color: Option<crate::runtime::terminal_color::TerminalColorRequest>,
    harness_id: Option<&str>,
    session_harness: Option<&crate::harness::registry::ResolvedHarness>,
    resolved_launch: &ResolvedSessionLaunch,
    initial_prompt: Option<&str>,
    managed_worktree_root: Option<String>,
    integration_enabled: bool,
) -> (
    crate::runtime::session_runtime::SessionRuntime,
    tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
) {
    let (mut runtime, control_rx) = crate::runtime::session_runtime::SessionRuntime::live(
        crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
        crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
    );
    let has_managed_worktree = managed_worktree_root.is_some();
    runtime.managed_worktree_root = managed_worktree_root;
    runtime.terminal_color = crate::runtime::terminal_color::resolve_launch(
        terminal_color,
        harness_id,
        &resolved_launch.command,
    );
    if let Some(harness) = session_harness {
        runtime.claude_command_digest = crate::http::quota_handlers::claude_launch_command_digest(
            harness,
            &resolved_launch.command.program,
        );
        runtime.terminal_status_request =
            crate::runtime::terminal_status_launch::LaunchRequest::new(
                harness,
                &resolved_launch.command,
                resolved_launch.model.as_deref(),
                crate::runtime::terminal_status_launch::LaunchIntent::Fresh { initial_prompt },
            );
        if !has_managed_worktree {
            runtime.worktree_instruction_request =
                crate::runtime::worktree_instructions::LaunchRequest::new(
                    harness,
                    crate::runtime::worktree_instructions::InstructionIntent::NewSession,
                    integration_enabled,
                    &resolved_launch.command,
                    resolved_launch.model.as_deref(),
                );
        }
    }
    (runtime, control_rx)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn windows_image_workspace_changed(
    workspace: Option<&WorkspaceState>,
    staged_images: &StagedCreateImages,
    metadata_root: &Path,
) -> bool {
    let Some((_, lease)) = staged_images.namespace.as_ref() else {
        return false;
    };
    workspace.is_none_or(|ws| {
        ws.lease.as_ref().map(Arc::as_ptr) != lease.as_ref().map(Arc::as_ptr)
            || ws.metadata.root_path().as_path() != metadata_root
    })
}

async fn acquire_create_workspace_for_admission<'a, F, Fut>(
    state: &'a AppState,
    workspace_ctx: &CreateWorkspaceContext,
    fixed_workspace: bool,
    staged_images: &StagedCreateImages,
    meta_git_ctx: &mut git::GitContext,
    scan_git: &F,
) -> Result<Option<std::sync::MutexGuard<'a, Option<WorkspaceState>>>, SessionError>
where
    F: Fn(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<git::GitContext, SessionError>>,
{
    let mut metadata_git_cwd = workspace_ctx.parent_path.clone();
    let mut scanned_workspace_reader = workspace_ctx.reader.clone();
    let mut scanned_workspace_lease = workspace_ctx.lease.clone();
    loop {
        let next_cwd = {
            let workspace = state.workspace.lock().unwrap();
            let same_scan_owner = workspace.as_ref().is_some_and(|ws| {
                Arc::ptr_eq(&scanned_workspace_reader, &ws.metadata.session_reader())
                    && option_lease_ptr_eq(&scanned_workspace_lease, &ws.lease)
            });
            #[cfg(all(windows, target_arch = "x86_64"))]
            if windows_image_workspace_changed(
                workspace.as_ref(),
                staged_images,
                &workspace_ctx.metadata_root,
            ) {
                return Ok(None);
            }
            match workspace.as_ref() {
                Some(ws) if ws.path == metadata_git_cwd && same_scan_owner => {
                    return Ok(Some(workspace));
                }
                Some(ws) if ws.path == metadata_git_cwd => return Ok(None),
                _ if staged_images.bundle.is_some() || fixed_workspace => {
                    return Ok(None);
                }
                Some(ws) => {
                    scanned_workspace_reader = ws.metadata.session_reader();
                    scanned_workspace_lease = ws.lease.clone();
                    ws.path.clone()
                }
                None => return Ok(None),
            }
        };
        *meta_git_ctx = scan_git(next_cwd.clone()).await?;
        metadata_git_cwd = next_cwd;
    }
}

const CREATED_RECORD_NOT_SAVED: &str =
    "Cannot save the new session. Check storage access and retry.";

fn persist_created_session_records(
    ws: &WorkspaceState,
    inputs: &CreatedRecordInputs<'_>,
    image_bundle: &mut Option<crate::image_context::ImageBundle>,
    reserved: bool,
) -> Result<(), SessionError> {
    if let Some(managed) = inputs.managed_record {
        ws.metadata
            .organization
            .set_managed_worktree(inputs.id, inputs.created_at, managed.clone())
            .map_err(|error| {
                tracing::error!(session_id = %inputs.id, %error, "managed worktree ownership persistence failed");
                SessionError::Internal("Cannot save managed worktree state. Check storage access and retry.")
            })?;
    }
    let record = created_session_record(ws, inputs);
    let saved = if reserved {
        ws.metadata.try_create_session(&record)
    } else {
        ws.metadata
            .try_write_session(&record)
            .map_err(SessionTransactionError::Io)
    };
    if let Err(error) = saved {
        if matches!(error, SessionTransactionError::Conflict) {
            return Err(SessionError::Conflict);
        }
        tracing::error!(session_id = %inputs.id, %error, "new session persistence failed");
        if inputs.managed_record.is_some() {
            // Only discard the unpublished record. Transfer fences and the
            // existing checkout must survive an interrupted admission.
            if let Err(error) = ws.metadata.organization.remove(inputs.id) {
                tracing::error!(session_id = %inputs.id, %error, "ownership rollback failed");
            }
        }
        return Err(SessionError::Internal(CREATED_RECORD_NOT_SAVED));
    }
    if let Some(bundle) = image_bundle.as_mut() {
        bundle.accept();
    }
    Ok(())
}

fn created_session_record(
    ws: &WorkspaceState,
    inputs: &CreatedRecordInputs<'_>,
) -> metadata::SessionMetadata {
    metadata::SessionMetadata {
        worktree_binding: inputs.initial_worktree_binding.cloned(),
        provenance: Default::default(),
        id: inputs.id.to_string(),
        label: inputs.info.label.clone(),
        label_source: if inputs.initial_prompt_label.is_some() {
            metadata::LabelSource::InitialPrompt
        } else {
            metadata::LabelSource::Placeholder
        },
        label_from_initial_prompt: inputs.initial_prompt_label.is_some(),
        label_context_refined: false,
        workspace: ws.path.display().to_string(),
        task: String::new(),
        harness: inputs
            .resolved_launch
            .session_harness_id
            .clone()
            .unwrap_or_default(),
        model: inputs.resolved_launch.model.clone().unwrap_or_default(),
        cwd: inputs.info.cwd.clone(),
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
        provider_id: inputs.resolved_launch.provider_id.clone(),
        provider_label: inputs.resolved_launch.provider_label.clone(),
        provider_model: None,
        provider_state: None,
        created_at: inputs.created_at.to_string(),
        last_activity: inputs.created_at.to_string(),
        last_output_at: None,
        metadata_source: "process".into(),
        metadata_confidence: 1.0,
        repo_root: inputs.meta_git_ctx.repo_root.clone(),
        branch: inputs.meta_git_ctx.branch.clone(),
        dirty: inputs
            .meta_git_ctx
            .unavailable_reason
            .is_none()
            .then_some(inputs.meta_git_ctx.dirty),
        changed_files: inputs
            .meta_git_ctx
            .unavailable_reason
            .is_none()
            .then_some(inputs.meta_git_ctx.changed_files),
        is_worktree: Some(inputs.meta_git_ctx.is_worktree),
        last_user_input: None,
        resume: inputs.info.resume.clone(),
        resume_options: vec![],
        harness_session_id_source: None,
        harness_session_id_confidence: None,
        harness_session_id_captured_at: None,
        resumed_from: inputs.info.resumed_from.clone(),
        continuation_lineage: inputs.info.continuation_lineage.clone(),
    }
}

fn retire_failed_created_session(
    state: &Arc<AppState>,
    id: &str,
    run_generation: crate::runtime::session_runtime::RuntimeGeneration,
) {
    crate::runtime::session_runtime::close_runtime_generation(state, id, Some(run_generation));
    let retired = {
        let mut sessions = state.sessions.lock().unwrap();
        if sessions
            .get(id)
            .is_some_and(|h| h.runtime.run_generation() == run_generation)
        {
            sessions.remove(id)
        } else {
            None
        }
    };
    drop(retired);
}

async fn admit_created_session_after_provision<F, Fut>(
    inputs: CreateAdmissionInputs<'_>,
    scan_git: &F,
) -> Result<AdmittedCreatedSession, SessionError>
where
    F: Fn(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<git::GitContext, SessionError>>,
{
    let CreateAdmissionInputs {
        state,
        id,
        reservation,
        workspace_ctx,
        cwd,
        session_harness,
        mut resolved_launch,
        validated_images,
        integration_enabled,
        provisioned_worktree,
        req_prompt,
        continuation_lineage,
        terminal_color,
        kill_tx,
    } = inputs;
    let transfer = workspace_ctx.transfer.as_ref();
    let initial_worktree_binding = transfer
        .map(|(_, owner)| owner.binding.clone())
        .or_else(|| {
            provisioned_worktree.map(|provisioned| crate::session_location::WorktreeBinding {
                root: crate::session_location::normalize_windows_path(&provisioned.record.root),
                common_dir: crate::session_location::normalize_windows_path(
                    &provisioned.record.common_dir,
                ),
            })
        });
    let git_ctx = scan_git(PathBuf::from(&cwd)).await?;
    if let Some(original) = &reservation {
        if !original.directory_is_current()
            || git_ctx.unavailable_reason.is_some()
            || !git_ctx.is_worktree
            || git_ctx.repo_root.as_deref().map(Path::new) != Some(Path::new(&cwd))
            || git_ctx.branch.is_none()
            || git_ctx.branch.as_deref() != original.branch()
        {
            return Err(SessionError::Conflict);
        }
    }
    let now = iso_now();
    let mut info = build_created_session_info(
        id,
        &now,
        cwd,
        &resolved_launch,
        &git_ctx,
        initial_worktree_binding.clone(),
        continuation_lineage,
    );

    let mut staged_images =
        stage_create_image_context(state, id, &workspace_ctx.metadata_root, validated_images)
            .await?;
    let (initial_prompt, runtime_initial_prompt) =
        prepare_create_initial_prompt(req_prompt, &mut resolved_launch, &staged_images)?;
    let command = resolved_launch.command.clone();
    let initial_prompt_label = initial_prompt
        .as_deref()
        .map(|prompt| prompt.chars().take(100).collect::<String>())
        .filter(|label| peon::is_descriptive_input(label));
    // A hookless harness never gets a `report_attention` call, so the initial
    // prompt must arm the same fallback a typed-and-submitted command would, or the session's
    // first turn never promotes past creating/idle while Peon is disabled.
    // The banner grace is zero here on purpose: `start_session_runtime`
    // re-bases the deadline onto its post-spawn `startup_grace_ends_at`
    // before any output can be consumed (issue #390).
    let pending_work_signal = initial_prompt
        .as_deref()
        .filter(|prompt| !prompt.is_empty() && !resolved_launch.active_work_hook)
        .map(|prompt| {
            crate::runtime::session_runtime::arm_pending_work_signal(
                prompt,
                tokio::time::Instant::now(),
                std::time::Duration::ZERO,
            )
        });
    // Startup prompts bypass keystroke-based label seeding. Seed the label
    // here and let Peon's topic inference refine it (ADR 0029).
    if let Some(label_line) = initial_prompt_label.as_ref() {
        info.label = label_line.clone();
    }

    let managed_worktree_root = provisioned_worktree
        .map(|provisioned| provisioned.record.root.clone())
        .or_else(|| transfer.and_then(|(_, owner)| owner.managed.as_ref().map(|w| w.root.clone())));
    let (mut runtime, control_rx) = build_created_session_runtime(
        terminal_color,
        info.harness_id.as_deref(),
        session_harness,
        &resolved_launch,
        initial_prompt.as_deref(),
        managed_worktree_root.clone(),
        integration_enabled,
    );
    let run_generation = runtime.run_generation();
    let output_tx = runtime.output_tx.clone();

    // All scans precede admission and hold no workspace lock. Normally the
    // response and durable record share one snapshot. Preserve the existing
    // persistence destination if the workspace changed during detection,
    // rescanning that path and revalidating it before any session side effects.
    let mut meta_git_ctx = git_ctx;
    let original;
    let mut transfer_store = None;
    let mut transfer_writes = None;
    let mut startup_managed_rollback = None;
    let mut pending = None;
    let mut persist_result = Ok(());
    let reserved = reservation.is_some();

    let sql_transfer_writes = if transfer.is_some() {
        let workspace = state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .and_then(|ws| sql_writes::SessionWrites::for_workspace(state, ws))
    } else {
        None
    };

    if let (Some((request, owner)), Some(writes)) = (transfer, sql_transfer_writes) {
        let lineage = info
            .continuation_lineage
            .as_ref()
            .ok_or(SessionError::Conflict)?;
        if lineage.predecessor_session_id == id {
            return Err(SessionError::Conflict);
        }
        // Acquire predecessor reservation and session lanes BEFORE final
        // re-inspection so no concurrent resume, organization action, or agent
        // patch can mutate predecessor state or runtime identity between
        // inspection and commit grant.
        let (pred_reservation, to_lane, org_store, ws_lease) = {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
            let org = &ws.metadata.organization;
            if !writes.owns(ws)
                || ws.path != workspace_ctx.parent_path
                || !Arc::ptr_eq(&workspace_ctx.reader, &ws.metadata.session_reader())
                || !option_lease_ptr_eq(&workspace_ctx.lease, &ws.lease)
                || !org.permits_directory(&ws.path.to_string_lossy(), id)
                || !org.permits_directory(&info.cwd, id)
            {
                return Err(SessionError::Conflict);
            }
            let pred_reservation = org
                .reserve(&lineage.predecessor_session_id)
                .ok_or(SessionError::Conflict)?;
            let to_lane = writes.try_turn(id).ok_or(SessionError::Conflict)?;
            (pred_reservation, to_lane, org.clone(), ws.lease.clone())
        };
        let from_lane = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            writes.turn(&lineage.predecessor_session_id),
        )
        .await
        .map_err(|_| SessionError::Conflict)?
        .map_err(|_| SessionError::Conflict)?;

        let current =
            worktree_transfer::inspect_sql(state, &writes, request, lineage, true).await?;
        if &current != owner || info.cwd != current.binding.root {
            return Err(SessionError::Conflict);
        }
        let record_inputs = CreatedRecordInputs {
            id,
            created_at: &info.created_at,
            info: &info,
            resolved_launch: &resolved_launch,
            initial_prompt_label: initial_prompt_label.as_ref(),
            initial_worktree_binding: initial_worktree_binding.as_ref(),
            meta_git_ctx: &meta_git_ctx,
            managed_record: current.managed.as_ref(),
        };
        let record = {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
            let org = &ws.metadata.organization;
            if !writes.owns(ws)
                || ws.path != workspace_ctx.parent_path
                || !Arc::ptr_eq(&workspace_ctx.reader, &ws.metadata.session_reader())
                || !option_lease_ptr_eq(&workspace_ctx.lease, &ws.lease)
                || !org.permits_directory(&ws.path.to_string_lossy(), id)
                || !org.permits_directory(&info.cwd, id)
            {
                return Err(SessionError::Conflict);
            }
            runtime.bind_workspace_lease(ws.lease.as_ref());
            runtime.bind_output_recency_store(ws.metadata.session_reader());
            created_session_record(ws, &record_inputs)
        };
        original = None;
        let successor_document = serde_json::to_value(&record)
            .map_err(|_| SessionError::Internal(CREATED_RECORD_NOT_SAVED))?;
        let admission = crate::session_store::SqlWorktreeTransferAdmission {
            predecessor_id: lineage.predecessor_session_id.clone(),
            predecessor_created_at: current.created_at.clone(),
            expected_predecessor_organization_revision: current.organization_revision,
            expected_predecessor_managed_worktree: current.managed.clone(),
            canonical_root: current.binding.root.clone(),
            successor_document,
            successor_managed_worktree: current.managed.clone(),
            fenced_at: info.created_at.clone(),
        };
        let resources = crate::session_store::RuntimeWriteResources::new(from_lane, ws_lease)
            .with_secondary_lane(to_lane)
            .with_organization(pred_reservation);
        let handle = SessionHandle {
            info: info.clone(),
            active_work_hook: resolved_launch.active_work_hook,
            kill_tx: kill_tx.clone(),
            output_buffer: peon::RingBuffer::new(state.peon.config.max_lines),
            scan_buf: String::new(),
            pending_work_signal,
            runtime,
            terminal_attached: false,
            resume_in_progress: false,
            capacity: crate::capacity_state::CapacityState::default(),
        };
        let task_state = state.clone();
        let task_writes = writes.clone();
        let task_parent_path = workspace_ctx.parent_path.clone();
        let task_reader = workspace_ctx.reader.clone();
        let task_lease = workspace_ctx.lease.clone();
        let task_from_id = lineage.predecessor_session_id.clone();
        let task_to_id = id.to_owned();
        let task_root = current.binding.root.clone();
        let task_runtime_key = current.runtime_key.clone();

        // Track whether the caller future is still awaiting admission. If the
        // caller drops before `ExecutionRequest`, abort before `exec_req.grant()`
        // so we neither commit an orphaned `creating` session nor strand
        // `root-<sha256>.owner`.
        struct CallerAliveGuard(Arc<std::sync::atomic::AtomicBool>, bool);
        impl Drop for CallerAliveGuard {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.store(false, std::sync::atomic::Ordering::Release);
                }
            }
        }
        let caller_alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut caller_alive_guard = CallerAliveGuard(caller_alive.clone(), false);

        // Run root-claim acquisition, SQLite transfer commit, and rollback in a
        // spawned task so cancelling the outer HTTP request future never
        // strands `root-<sha256>.owner` on disk without a committed successor.
        let admit_task = tokio::spawn(async move {
            let org_for_claim = org_store.clone();
            let to_id_claim = task_to_id.clone();
            let root_for_claim = task_root.clone();
            let transfer_leases = tokio::task::spawn_blocking(move || {
                org_for_claim.acquire_transfer_root_and_leases(&to_id_claim, &root_for_claim)
            })
            .await
            .map_err(|_| SessionError::Conflict)?
            .map_err(|_| SessionError::Conflict)?;

            #[cfg(test)]
            worktree_transfer::run_post_claim_hook(&task_to_id, &task_root).await;

            let installed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let installed_check = installed.clone();
            let auth_state = task_state.clone();
            let auth_writes = task_writes.clone();
            let auth_parent_path = task_parent_path;
            let auth_reader = task_reader;
            let auth_lease = task_lease;
            let auth_from_id = task_from_id;
            let auth_to_id = task_to_id.clone();
            let auth_root = task_root.clone();
            let auth_runtime_key = task_runtime_key;
            let auth_caller_alive = caller_alive;

            let admit_result = task_writes
                .admit_worktree_transfer(admission, resources, move |exec_req| {
                    if !auth_caller_alive.load(std::sync::atomic::Ordering::Acquire) {
                        return Err(crate::session_store::StoreError::Conflict);
                    }
                    let workspace = auth_state.workspace.lock().unwrap();
                    let Some(ws) = workspace.as_ref() else {
                        return Err(crate::session_store::StoreError::Conflict);
                    };
                    if !auth_writes.owns(ws)
                        || ws.path != auth_parent_path
                        || !Arc::ptr_eq(&auth_reader, &ws.metadata.session_reader())
                        || !option_lease_ptr_eq(&auth_lease, &ws.lease)
                    {
                        return Err(crate::session_store::StoreError::Conflict);
                    }
                    let mut sessions = auth_state.sessions.lock().unwrap();
                    let pids = auth_state.session_pids.lock().unwrap();
                    let reported_cwds = auth_state.peon.reported_cwd.read().unwrap();
                    let pred_handle = sessions.get(&auth_from_id);
                    if !session_actions::runtime_closed(
                        pred_handle,
                        pids.contains_key(&auth_from_id),
                    ) || session_actions::runtime_key(pred_handle) != auth_runtime_key
                        || crate::managed_worktree::other_live_session_uses_worktree(
                            &auth_from_id,
                            Path::new(&auth_root),
                            &sessions,
                            &pids,
                            &reported_cwds,
                        )
                        || sessions.contains_key(&auth_to_id)
                    {
                        return Err(crate::session_store::StoreError::Conflict);
                    }
                    let grant = exec_req.grant()?;
                    sessions.insert(auth_to_id, handle);
                    installed_check.store(true, std::sync::atomic::Ordering::Release);
                    drop(reported_cwds);
                    drop(pids);
                    drop(sessions);
                    drop(workspace);
                    Ok(grant)
                })
                .await;
            drop(transfer_leases);

            if let Err(error) = admit_result {
                if installed.load(std::sync::atomic::Ordering::Acquire) {
                    retire_failed_created_session(&task_state, &task_to_id, run_generation);
                }
                let org_release = org_store.clone();
                let root_release = task_root;
                let id_release = task_to_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    org_release.release_root(&root_release, &id_release)
                })
                .await;
                return Err(
                    if matches!(error, crate::session_store::StoreError::Conflict) {
                        SessionError::Conflict
                    } else {
                        tracing::error!(session_id = %task_to_id, %error, "SQLite worktree transfer admission failed");
                        SessionError::Internal(CREATED_RECORD_NOT_SAVED)
                    },
                );
            }
            Ok(())
        });

        let admitted_ok = admit_task
            .await
            .map_err(|_| SessionError::Internal(CREATED_RECORD_NOT_SAVED))?;
        caller_alive_guard.1 = true;
        admitted_ok?;
        if let Some(bundle) = staged_images.bundle.as_mut() {
            bundle.accept();
        }
        transfer_writes = Some(writes);
    } else {
        let saved = saved_predecessor(state, info.continuation_lineage.as_ref()).await?;
        // A reserved child cannot transfer or rescan another workspace.
        // Finish the bounded read before taking either registration lock.
        let reviewed = match &reservation {
            Some(original) => Some(
                research_bridge::check_prepared(
                    original,
                    state,
                    &resolved_launch,
                    initial_prompt.as_deref(),
                    runtime_initial_prompt.as_deref(),
                )
                .await?,
            ),
            None => None,
        };
        let blocked_writes = 'register: {
            let Some(creation_workspace) = acquire_create_workspace_for_admission(
                state,
                workspace_ctx,
                reserved || provisioned_worktree.is_some(),
                &staged_images,
                &mut meta_git_ctx,
                scan_git,
            )
            .await?
            else {
                return Err(SessionError::Conflict);
            };
            if let Some(ws) = creation_workspace.as_ref() {
                let org = &ws.metadata.organization;
                if !org.permits_directory(&ws.path.to_string_lossy(), id)
                    || !org.permits_directory(&info.cwd, id)
                {
                    return Err(SessionError::Conflict);
                }
                if let Some(lineage) = &info.continuation_lineage {
                    if ws.path != workspace_ctx.parent_path
                        || !Arc::ptr_eq(&workspace_ctx.reader, &ws.metadata.session_reader())
                        || !option_lease_ptr_eq(&workspace_ctx.lease, &ws.lease)
                    {
                        return Err(SessionError::Conflict);
                    }
                    if let Some((request, owner)) = transfer {
                        let current = worktree_transfer::inspect(state, ws, request, lineage)?;
                        if &current != owner || info.cwd != current.binding.root {
                            return Err(SessionError::Conflict);
                        }
                        transfer_store = Some(org.clone());
                        org.reserve_transfer(
                            &lineage.predecessor_session_id,
                            id,
                            &current.binding.root,
                        )
                        .map_err(|_| SessionError::Conflict)?;
                    } else if ordinary_predecessor(ws, lineage, saved.as_ref())?
                        != workspace_ctx.predecessor_created_at
                    {
                        return Err(SessionError::Conflict);
                    }
                }
                runtime.bind_workspace_lease(ws.lease.as_ref());
                runtime.bind_output_recency_store(ws.metadata.session_reader());
            }
            original = creation_workspace.as_ref().and_then(|ws| {
                research_bridge::OriginalSession::capture(
                    workspace_ctx,
                    ws,
                    &info,
                    &runtime,
                    reservation,
                )
            });
            if reserved && original.is_none() {
                return Err(SessionError::Conflict);
            }
            let record = CreatedRecordInputs {
                id,
                created_at: &info.created_at,
                info: &info,
                resolved_launch: &resolved_launch,
                initial_prompt_label: initial_prompt_label.as_ref(),
                initial_worktree_binding: initial_worktree_binding.as_ref(),
                meta_git_ctx: &meta_git_ctx,
                managed_record: provisioned_worktree
                    .map(|worktree| &worktree.record)
                    .or_else(|| transfer.and_then(|(_, owner)| owner.managed.as_ref())),
            };
            let writes = creation_workspace
                .as_ref()
                .and_then(|ws| sql_writes::SessionWrites::for_workspace(state, ws));
            if let (Some(writes), Some(ws)) = (&writes, creation_workspace.as_ref()) {
                let record = created_session_record(ws, &record);
                pending = PendingCreation::begin(writes.clone(), ws, record);
            }
            let mut sessions = state.sessions.lock().unwrap();
            // A competing admission can own both the handle and the SQL lane.
            // Report the duplicate before interpreting a busy lane as a save error.
            if reserved && sessions.contains_key(id) {
                return Err(SessionError::Conflict);
            }
            if writes.is_some() && pending.is_none() {
                break 'register writes;
            }
            // Both stores register here. Recheck the name and stamp after
            // any lock wait, before publishing a handle or starting a save.
            if reviewed
                .as_ref()
                .is_some_and(|h| !h.executable_is_current())
            {
                return Err(SessionError::Conflict);
            }
            sessions.insert(
                id.to_string(),
                SessionHandle {
                    info: info.clone(),
                    active_work_hook: resolved_launch.active_work_hook,
                    kill_tx: kill_tx.clone(),
                    output_buffer: peon::RingBuffer::new(state.peon.config.max_lines),
                    scan_buf: String::new(),
                    pending_work_signal,
                    runtime,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: crate::capacity_state::CapacityState::default(),
                },
            );
            drop(sessions);
            #[cfg(test)]
            evaluation_close_tests::attach_creation(state, id);

            if let Some(ref ws) = *creation_workspace {
                startup_managed_rollback =
                    provisioned_worktree.map(|provisioned| StartupManagedRollback {
                        parent_ws: ws.path.clone(),
                        record: provisioned.record.clone(),
                        base_oid: provisioned.base_oid.clone(),
                        org_store: ws.metadata.organization.clone(),
                        created_at: info.created_at.clone(),
                        writes,
                    });
                if pending.is_none() {
                    persist_result = persist_created_session_records(
                        ws,
                        &record,
                        &mut staged_images.bundle,
                        reserved,
                    );
                }
            }
            None
        };
        if let Some(writes) = blocked_writes {
            // A reader can hold a saved child's lane without a live handle. Check
            // the same store after releasing both guards, only to classify refusal.
            if reserved && matches!(writes.store().session_id_occupied(id).await, Ok(true)) {
                return Err(SessionError::Conflict);
            }
            return Err(SessionError::Internal(CREATED_RECORD_NOT_SAVED));
        }
        if let Some(pending) = pending {
            let worktree = provisioned_worktree.map(|provisioned| provisioned.record.clone());
            persist_result = pending.save(worktree).await.map_err(|error| {
                if reserved && matches!(error, crate::session_store::StoreError::Conflict) {
                    return SessionError::Conflict;
                }
                tracing::error!(session_id = %id, %error, "new session persistence failed");
                SessionError::Internal(CREATED_RECORD_NOT_SAVED)
            });
            if persist_result.is_ok() {
                if let Some(bundle) = staged_images.bundle.as_mut() {
                    bundle.accept();
                }
            }
        }
        if let Err(error) = persist_result {
            retire_failed_created_session(state, id, run_generation);
            return Err(error);
        }
    }

    #[cfg(not(all(windows, target_arch = "x86_64")))]
    drop(staged_images.bundle);
    #[cfg(all(windows, target_arch = "x86_64"))]
    drop((staged_images.record_directory, staged_images.namespace));

    // Only touch the existing checkout after durable admission. Never roll it
    // back as a newly provisioned directory, even if hook setup fails.
    if let Some(mut record) = transfer.and_then(|(_, owner)| owner.managed.clone()) {
        if transfer_writes.is_some() || transfer_store.is_some() {
            record.hook_note = None;
            let reconciled = reconcile_provisioned_worktree_hooks(
                state,
                &workspace_ctx.parent_path,
                session_harness,
                &mut resolved_launch,
                &mut record,
            )
            .await;
            let result = match reconciled {
                Ok(()) => {
                    if let Some(writes) = transfer_writes.as_ref() {
                        writes
                            .update_managed_worktree_hooks(id, &info.created_at, record)
                            .await
                            .map_err(|_| SessionError::Conflict)
                    } else if let Some(org) = transfer_store.as_ref() {
                        org.set_managed_worktree(id, &info.created_at, record)
                            .map_err(|_| SessionError::Conflict)
                    } else {
                        Ok(())
                    }
                }
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                return Err(publish_startup_failure(
                    state.clone(),
                    id.to_string(),
                    run_generation,
                    crate::startup_failure::StartupError::classified(
                        crate::startup_failure::StartupFailureCode::StartupInternalFailed,
                        format!("Transfer hook setup failed: {error:?}"),
                    ),
                    crate::startup_failure::StartupOperation::Launch,
                )
                .await);
            }
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).ok_or(SessionError::Conflict)?;
            if handle.active_work_hook && !resolved_launch.active_work_hook {
                handle.active_work_hook = false;
                if let Some(prompt) = initial_prompt.as_deref().filter(|p| !p.is_empty()) {
                    let signal = crate::runtime::session_runtime::arm_pending_work_signal(
                        prompt,
                        tokio::time::Instant::now(),
                        std::time::Duration::ZERO,
                    );
                    handle.pending_work_signal = Some(signal);
                }
            }
        }
    }

    Ok(AdmittedCreatedSession {
        original,
        info,
        initial_prompt,
        initial_prompt_label,
        startup: CreatedRuntimeStartup {
            transfer_store,
            transfer_writes,
            state: state.clone(),
            id: id.to_string(),
            harness_id: resolved_launch.session_harness_id,
            command,
            runtime_initial_prompt,
            managed_worktree_root,
            control_rx,
            output_tx,
            kill_tx,
            run_generation,
            startup_managed_rollback,
            #[cfg(all(windows, target_arch = "x86_64"))]
            image_bundle: staged_images.bundle,
            #[cfg(all(windows, target_arch = "x86_64"))]
            image_route: staged_images.route,
        },
    })
}

async fn rollback_managed_worktree_after_startup_failure(
    startup_state: &Arc<AppState>,
    startup_id: &str,
    rollback: StartupManagedRollback,
) {
    let Some(_reservation) = rollback.org_store.reserve(startup_id) else {
        return;
    };
    let peer_in_use = {
        let _projection = startup_state
            .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
        let sessions = startup_state.sessions.lock().unwrap();
        let session_pids = startup_state.session_pids.lock().unwrap();
        let reported_cwds = startup_state.peon.reported_cwd.read().unwrap();
        crate::managed_worktree::other_live_session_uses_worktree(
            startup_id,
            Path::new(&rollback.record.root),
            &sessions,
            &session_pids,
            &reported_cwds,
        )
    };
    if peer_in_use {
        return;
    }
    let outcome = crate::managed_worktree::rollback_unused_worktree(
        &rollback.parent_ws,
        &rollback.record,
        &rollback.base_oid,
    )
    .await;
    if let Some(writes) = &rollback.writes {
        let created = &rollback.created_at;
        let recorded = writes
            .record_worktree_cleanup(startup_id, created, outcome.status(), outcome.note())
            .await;
        if let Err(err) = recorded {
            tracing::warn!(
                session_id = %startup_id,
                %err,
                "failed to persist managed worktree rollback state after startup failure"
            );
        } else if outcome == crate::managed_worktree::CleanupOutcome::Removed {
            let org = rollback.org_store.clone();
            let root = crate::session_location::normalize_windows_path(&rollback.record.root);
            let id = startup_id.to_owned();
            let _ = tokio::task::spawn_blocking(move || org.release_root(&root, &id)).await;
        }
        startup_state.updates.sessions_changed();
        return;
    }
    let _projection = startup_state
        .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionApplication);
    let still_owned = {
        let ws_guard = startup_state.workspace.lock().unwrap();
        ws_guard.as_ref().is_some_and(|ws| {
            Arc::ptr_eq(&ws.metadata.organization, &rollback.org_store)
                && ws
                    .metadata
                    .try_read_revisioned_session(startup_id)
                    .ok()
                    .flatten()
                    .is_some_and(|r| r.metadata.created_at == rollback.created_at)
        })
    };
    if !still_owned {
        return;
    }
    if let Err(err) = rollback.org_store.update_managed_worktree_cleanup(
        startup_id,
        &rollback.created_at,
        outcome.status(),
        outcome.note(),
    ) {
        tracing::warn!(
            session_id = %startup_id,
            %err,
            "failed to persist managed worktree rollback state after startup failure"
        );
    }
    startup_state.updates.sessions_changed();
}

fn spawn_created_session_startup(startup: CreatedRuntimeStartup) {
    #[cfg(all(test, windows, target_arch = "x86_64"))]
    let image_fixture = crate::image_context::capture_windows_image_fixture();
    let CreatedRuntimeStartup {
        transfer_store,
        transfer_writes,
        state: startup_state,
        id: startup_id,
        harness_id: startup_harness_id,
        command,
        runtime_initial_prompt,
        managed_worktree_root: startup_managed_root,
        control_rx,
        output_tx,
        kill_tx,
        run_generation,
        startup_managed_rollback,
        #[cfg(all(windows, target_arch = "x86_64"))]
        image_bundle,
        #[cfg(all(windows, target_arch = "x86_64"))]
        image_route,
    } = startup;
    let startup_executable = command.program.clone();
    let runtime_future = crate::runtime::session_runtime::start_session_runtime(
        startup_state.clone(),
        crate::runtime::session_runtime::SessionRuntimeLaunch {
            id: startup_id.clone(),
            command,
            initial_prompt: runtime_initial_prompt,
            control_rx,
            output_tx,
            kill_rx: kill_tx.subscribe(),
            initial_size: PtySize {
                rows: crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                cols: crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                pixel_width: 0,
                pixel_height: 0,
            },
        },
    );
    tokio::spawn(async move {
        let operation_state = startup_state.clone();
        let operation_id = startup_id.clone();
        let start_result = tokio::spawn(async move {
            match prepare_prompt_authority_generation(
                &operation_state,
                &operation_id,
                startup_harness_id.as_deref(),
                &startup_executable,
                None,
                startup_managed_root.as_deref().map(Path::new),
            ) {
                Ok(()) => {
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    let _image_pins = if let Some(bundle) = &image_bundle {
                        #[cfg(test)]
                        let pins = match &image_fixture {
                            Some(fixture) => fixture.observe_bundle(bundle),
                            None => bundle.verify_dispatch_paths(),
                        };
                        #[cfg(not(test))]
                        let pins = bundle.verify_dispatch_paths();
                        pins.map_err(|error| {
                            crate::startup_failure::StartupError::classified(
                                crate::startup_failure::StartupFailureCode::ImageAttachmentUnavailable,
                                error,
                            )
                        })?
                    } else {
                        Vec::new()
                    };
                    let result = runtime_future.await;
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    drop((image_bundle, image_route));
                    result
                }
                Err(error) => {
                    drop(runtime_future);
                    Err(error.into())
                }
            }
        })
        .await
        .unwrap_or_else(|error| Err(format!("runtime startup task failed: {error}").into()));
        match start_result {
            Ok(()) => {
                let now = iso_now();
                if let Some(writes) = transfer_writes {
                    if let Err(error) = writes.finish_worktree_transfer(&startup_id).await {
                        tracing::error!(
                            session_id = %startup_id,
                            %error,
                            "SQLite worktree transfer remains blocked"
                        );
                    } else {
                        startup_state.updates.sessions_changed();
                    }
                } else if let Some(store) = transfer_store {
                    if let Err(error) = store.finish_transfer(&startup_id) {
                        tracing::error!(%error, "Worktree transfer remains blocked");
                    }
                }
                let ws_guard = startup_state.workspace.lock().unwrap();
                if let Some(ref ws) = *ws_guard {
                    ws.metadata.append_event(
                        &startup_id,
                        &metadata::Event {
                            event_type: "session.created".into(),
                            timestamp: now,
                            status: "running".into(),
                            observed_status: None,
                            confidence: None,
                            summary: None,
                            source: None,
                            recommendation_id: None,
                        },
                    );
                }
            }
            Err(error) => {
                tracing::error!(session_id = %startup_id, %error, "failed to start session runtime");
                let failure_result = publish_startup_failure(
                    startup_state.clone(),
                    startup_id.clone(),
                    run_generation,
                    error,
                    crate::startup_failure::StartupOperation::Launch,
                )
                .await;
                if matches!(failure_result, SessionError::StartupFailed(_)) {
                    if let Some(rollback) = startup_managed_rollback {
                        rollback_managed_worktree_after_startup_failure(
                            &startup_state,
                            &startup_id,
                            rollback,
                        )
                        .await;
                    }
                }
            }
        }
    });
}

async fn create_session_workflow(
    state: Arc<AppState>,
    req: CreateSessionCommand,
    detect_git: impl Fn(&Path) -> git::GitContext + Send + Sync + 'static,
) -> Result<SessionInfo, crate::session_application::SessionError> {
    let admitted = admit_new_session(state.clone(), req, detect_git).await?;
    Ok(start_admitted(state, admitted).await)
}

async fn start_admitted(state: Arc<AppState>, mut admitted: AdmittedCreatedSession) -> SessionInfo {
    // Ordinary creation grants no research authority.
    drop(admitted.original);
    crate::session_projection::SessionProjection::new(state.clone())
        .project_started(&mut admitted.info)
        .await;
    if let (Some(prompt), Some(_)) = (
        admitted.initial_prompt.as_deref(),
        admitted.initial_prompt_label.as_ref(),
    ) {
        crate::runtime::terminal_runtime::queue_initial_prompt_label_hint(
            &state,
            &admitted.info.id,
            prompt.to_string(),
        );
    }

    // Spawn detached rather than awaiting: awaiting here would delay this
    // handler's response until after the PTY spawn completes, so the client
    // would never actually observe `status: "creating"` (issue #302) — the
    // response below always reports the pre-spawn record. Mirrors the
    // pattern resume_session's startup_task already proved safe, including
    // the generation guards that keep it correct against concurrent deletion.
    spawn_created_session_startup(admitted.startup);

    admitted.info.next_prompt_enabled = state.peon.config.enabled.then_some(true);
    admitted.info
}

async fn admit_new_session(
    state: Arc<AppState>,
    req: CreateSessionCommand,
    detect_git: impl Fn(&Path) -> git::GitContext + Send + Sync + 'static,
) -> Result<AdmittedCreatedSession, SessionError> {
    admit_with_transfer(state, req, detect_git, None).await
}

async fn admit_with_transfer(
    state: Arc<AppState>,
    req: CreateSessionCommand,
    detect_git: impl Fn(&Path) -> git::GitContext + Send + Sync + 'static,
    transfer: Option<worktree_transfer::Request>,
) -> Result<AdmittedCreatedSession, crate::session_application::SessionError> {
    let workspace_ctx = if let Some(request) = transfer {
        let mut context = snapshot_create_workspace(&state, None).await?;
        let lineage = req
            .continuation_lineage
            .as_ref()
            .ok_or(SessionError::Conflict)?;
        let sql_writes = {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
            sql_writes::SessionWrites::for_workspace(&state, ws)
        };
        let owner = if let Some(writes) = sql_writes {
            worktree_transfer::inspect_sql(&state, &writes, &request, lineage, false).await?
        } else {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().ok_or(SessionError::Conflict)?;
            worktree_transfer::inspect(&state, ws, &request, lineage)?
        };
        context.cwd = owner.binding.root.clone();
        context.transfer = Some((request, owner));
        context
    } else {
        snapshot_create_workspace(&state, req.continuation_lineage.as_ref()).await?
    };
    admit_in_workspace(state, req, detect_git, workspace_ctx, None).await
}

async fn admit_in_workspace(
    state: Arc<AppState>,
    mut req: CreateSessionCommand,
    detect_git: impl Fn(&Path) -> git::GitContext + Send + Sync + 'static,
    workspace_ctx: CreateWorkspaceContext,
    reservation: Option<research_bridge::ResearchReservation>,
) -> Result<AdmittedCreatedSession, SessionError> {
    let (id, mut cwd, reservation) = match reservation {
        Some(original) => {
            let (id, cwd, original) =
                research_bridge::select_child(&workspace_ctx, original).await?;
            (id, cwd, Some(original))
        }
        None => (
            uuid::Uuid::new_v4().to_string(),
            workspace_ctx.cwd.clone(),
            None,
        ),
    };
    let (managed_worktree_base_ref, registry) = if let Some(original) = &reservation {
        (
            None,
            research_bridge::check_request(original, &req, &state)?,
        )
    } else {
        let base_ref = resolve_create_worktree_base_ref(&req, &workspace_ctx.cwd)?;
        let registry = state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned")
            .clone();
        (base_ref, registry)
    };
    let mut resolved_launch =
        resolve_create_session_launch(&state, &registry, &req, cwd.clone()).await?;
    if req.continuation_lineage.is_some()
        && matches!(
            resolved_launch.session_harness_id.as_deref(),
            None | Some("generic-shell")
        )
    {
        return Err(SessionError::BadRequest(
            "Continuation handovers require a coding tool harness, not a plain shell.",
        ));
    }
    let session_harness = resolved_launch
        .session_harness_id
        .as_deref()
        .and_then(|id| registry.get(id));
    let validated_images = validate_create_session_images(
        &mut req,
        &cwd,
        &workspace_ctx.metadata_root,
        session_harness,
        &mut resolved_launch,
    )
    .await?;
    let integration_enabled = apply_create_launch_integration(
        &registry,
        session_harness,
        &workspace_ctx.metadata_root,
        &mut resolved_launch.command,
    )
    .await;

    let provisioned_worktree = if let Some(base_ref) = managed_worktree_base_ref.as_deref() {
        let provisioned = provision_create_session_worktree(
            &state,
            &workspace_ctx.parent_path,
            base_ref,
            req.initial_prompt.as_deref(),
            session_harness,
            &mut resolved_launch,
        )
        .await?;
        cwd = provisioned.record.root.clone();
        Some(provisioned)
    } else {
        None
    };

    let (kill_tx, _kill_rx) = tokio::sync::watch::channel(false);
    let detect_git = Arc::new(detect_git);
    let scan_git = |path: PathBuf| {
        let detect_git = Arc::clone(&detect_git);
        async move {
            tokio::task::spawn_blocking(move || detect_git(&path))
                .await
                .map_err(|error| {
                    tracing::error!(%error, "session creation Git detection task failed");
                    SessionError::Internal("session Git detection task failed")
                })
        }
    };

    match admit_created_session_after_provision(
        CreateAdmissionInputs {
            state: &state,
            id: &id,
            reservation,
            workspace_ctx: &workspace_ctx,
            cwd,
            session_harness,
            resolved_launch,
            validated_images,
            integration_enabled,
            provisioned_worktree: provisioned_worktree.as_ref(),
            req_prompt: req.initial_prompt,
            continuation_lineage: req.continuation_lineage,
            terminal_color: req.terminal_color,
            kill_tx,
        },
        &scan_git,
    )
    .await
    {
        Ok(admitted) => Ok(admitted),
        Err(err) => {
            rollback_provisioned_worktree_if_present(
                &workspace_ctx.parent_path,
                provisioned_worktree.as_ref(),
            )
            .await;
            Err(err)
        }
    }
}

fn normalize_hook_attention_status(status: &str, supports_active_work: bool) -> Option<String> {
    match status {
        "working" | "thinking" | "reasoning" if supports_active_work => Some("working".into()),
        "waiting_for_input" | "blocked" | "failed" | "done" | "stale" | "idle" => {
            Some(status.into())
        }
        _ => None,
    }
}

fn clear_claude_capacity_after_working(
    state: &Arc<AppState>,
    id: &str,
    observed_at: chrono::DateTime<chrono::Utc>,
) {
    let mut sessions = state.sessions.lock().unwrap();
    let Some(harness_id) = sessions
        .get(id)
        .and_then(|handle| handle.info.harness_id.as_deref())
        .map(str::to_owned)
        .filter(|harness_id| *harness_id == "claude-code")
    else {
        return;
    };
    if sessions.values().any(|handle| {
        handle.info.harness_id.as_deref() == Some(harness_id.as_str())
            && handle.capacity.at_usage_limit_latched
            && handle
                .runtime
                .usage_limit_latched_at
                .is_some_and(|latched_at| latched_at > observed_at)
    }) {
        return;
    }
    for handle in sessions.values_mut() {
        if handle.info.harness_id.as_deref() == Some(harness_id.as_str()) {
            handle.capacity.clear_latch_and_rearm();
            handle.runtime.usage_limit_latched_at = None;
            handle.runtime.usage_limit_evidence = None;
        }
    }
}

#[cfg(test)]
mod tests {
    include!("session_application/startup_failure_tests.rs");

    #[test]
    fn antigravity_initial_prompt_is_delivered_by_the_interactive_launch_only() {
        let registry = crate::harness::registry::resolve_document(
            &crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap(),
            &crate::harness::definition::HarnessUserDocument::default(),
        )
        .unwrap();
        let request = CreateSessionCommand {
            reasoning_effort: None,
            initial_images: vec![],
            expected_workspace_path: None,
            harness_id: Some("antigravity".into()),
            model: None,
            initial_prompt: None,
            ..Default::default()
        };
        let prompt = "--Explain why \"quoted text\" works.\nThen show an example.";
        let mut launch = resolve_session_launch(&registry, &request, "/repo".into());

        assert_eq!(launch.prepare_initial_prompt(Some(prompt.into())), None);
        assert_eq!(launch.command.program, "agy");
        assert_eq!(
            launch.command.args,
            ["--prompt-interactive=--Explain why \"quoted text\" works.\nThen show an example."]
        );

        let mut launch = resolve_session_launch(&registry, &request, "/repo".into());
        assert_eq!(launch.prepare_initial_prompt(None), None);
        assert_eq!(launch.prepare_initial_prompt(Some("  ".into())), None);
        assert!(launch.command.args.is_empty());

        let with_model = CreateSessionCommand {
            reasoning_effort: None,
            initial_images: vec![],
            expected_workspace_path: None,
            harness_id: Some("antigravity".into()),
            model: Some("gemini-4-neon-high".into()),
            initial_prompt: None,
            ..Default::default()
        };
        let mut launch_with_model = resolve_session_launch(&registry, &with_model, "/repo".into());
        assert_eq!(
            launch_with_model.prepare_initial_prompt(Some(prompt.into())),
            None
        );
        assert_eq!(launch_with_model.command.program, "agy");
        assert_eq!(
            launch_with_model.command.args,
            [
                "--model",
                "gemini-4-neon-high",
                "--prompt-interactive=--Explain why \"quoted text\" works.\nThen show an example.",
            ]
        );

        launch.command.args.push("--continue".into());
        assert_eq!(
            launch
                .prepare_initial_prompt(Some(prompt.into()))
                .as_deref(),
            Some(prompt),
        );
        assert_eq!(launch.command.args, ["--continue"]);

        launch.command.args.clear();
        launch.command.program = "custom-agy-wrapper".into();
        assert_eq!(
            launch
                .prepare_initial_prompt(Some(prompt.into()))
                .as_deref(),
            Some(prompt),
        );
        assert!(launch.command.args.is_empty());
    }

    #[test]
    fn interactive_effort_validates_catalog_and_builds_native_override() {
        let registry = crate::harness::registry::resolve_document(
            &crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap(),
            &crate::harness::definition::HarnessUserDocument::default(),
        )
        .unwrap();
        let request = CreateSessionCommand {
            reasoning_effort: None,
            initial_images: vec![],
            expected_workspace_path: None,
            harness_id: Some("codex".into()),
            model: Some("gpt-test".into()),
            initial_prompt: None,
            ..Default::default()
        };
        let mut launch = resolve_session_launch(&registry, &request, "/tmp".into());
        let options = vec![crate::providers::ProviderModelOption {
            id: "gpt-test".into(),
            display_name: "Test".into(),
            reasoning_efforts: vec![crate::providers::ProviderReasoningEffort {
                id: "high".into(),
                description: String::new(),
            }],
            default_reasoning_effort: None,
        }];
        let original = launch.command.args.clone();
        assert!(apply_session_effort(&mut launch, None, &[]).is_ok());
        assert_eq!(launch.command.args, original);
        assert!(apply_session_effort(&mut launch, Some("invalid"), &options).is_err());
        assert_eq!(launch.command.args, original);
        assert!(apply_session_effort(&mut launch, Some("high"), &options).is_ok());
        assert!(launch
            .command
            .args
            .ends_with(&["--config".into(), "model_reasoning_effort=\"high\"".into()]));
        let mut default_model = resolve_session_launch(&registry, &request, "/tmp".into());
        default_model.model = None;
        assert!(apply_session_effort(&mut default_model, Some("high"), &options).is_err());
        launch.session_harness_id = Some("generic-shell".into());
        assert!(apply_session_effort(&mut launch, Some("high"), &options).is_err());
    }
    pub(super) fn git_creation_request(state: &Arc<AppState>) -> CreateSessionCommand {
        // Exercise admission and persistence without starting a coding tool.
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                document
                    .overrides
                    .entry("opencode".into())
                    .or_default()
                    .launch = Some(harness::definition::LaunchPatch {
                    command: Some("orkworks-729-command-that-does-not-exist".into()),
                    ..Default::default()
                });
                Ok(())
            })
            .unwrap();
        CreateSessionCommand {
            reasoning_effort: None,
            initial_images: Vec::new(),
            expected_workspace_path: None,
            harness_id: Some("opencode".into()),
            model: None,
            initial_prompt: Some("Investigate Git scan responsiveness".into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn creation_storage_failure_rejects_before_startup_or_label_work() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let request = git_creation_request(&state);
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        // A file in place of the directory deterministically rejects writes,
        // including when tests run with privileges that bypass chmod failures.
        std::fs::create_dir_all(sessions_dir.parent().unwrap()).unwrap();
        std::fs::write(&sessions_dir, "blocked storage").unwrap();

        let result = SessionApplication::new(state.clone())
            .create_session(request)
            .await;

        assert_eq!(
            result.unwrap_err(),
            SessionError::Internal("Cannot save the new session. Check storage access and retry.")
        );
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(state.peon.label_hint.read().unwrap().is_empty());
        assert!(state.peon.label_pending.read().unwrap().is_empty());
        assert_eq!(
            std::fs::read_to_string(&sessions_dir).unwrap(),
            "blocked storage"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn creation_git_scan_keeps_health_requests_responsive() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let request = git_creation_request(&state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let health_url = format!("http://{}/health", listener.local_addr().unwrap());
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let started_tx = Mutex::new(Some(started_tx));
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let served_during_scan = Arc::new(AtomicBool::new(false));
        let observed = served_during_scan.clone();
        let creation = create_session_workflow(state.clone(), request, move |cwd| {
            if let Some(started_tx) = started_tx.lock().unwrap().take() {
                started_tx.send(()).unwrap();
                // Bound cleanup on the broken synchronous implementation, so
                // the regression fails instead of deadlocking its test worker.
                observed.store(
                    release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(2))
                        .is_ok(),
                    Ordering::SeqCst,
                );
            }
            git::detect(cwd)
        });
        let health = async {
            started_rx.await.unwrap();
            assert!(
                state.workspace.try_lock().is_ok(),
                "Git scanning must release the workspace lock"
            );
            let response = reqwest::get(health_url).await.unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let _ = release_tx.send(());
        };
        let (created, ()) = tokio::join!(creation, health);
        server.abort();
        assert_eq!(created.unwrap().status, "creating");
        assert!(
            served_during_scan.load(Ordering::SeqCst),
            "health request stalled until the Git scan ended"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn canceling_creation_during_git_scan_leaves_no_session_or_label_work() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let request = git_creation_request(&state);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let started_tx = Mutex::new(Some(started_tx));
        let (finished_tx, finished_rx) = tokio::sync::oneshot::channel();
        let finished_tx = Mutex::new(Some(finished_tx));
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let creation = tokio::spawn(create_session_workflow(
            state.clone(),
            request,
            move |cwd| {
                if let Some(started_tx) = started_tx.lock().unwrap().take() {
                    started_tx.send(()).unwrap();
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(2));
                }
                let context = git::detect(cwd);
                if let Some(finished_tx) = finished_tx.lock().unwrap().take() {
                    let _ = finished_tx.send(());
                }
                context
            },
        ));
        started_rx.await.unwrap();
        creation.abort();
        let _ = creation.await;
        let _ = release_tx.send(());
        finished_rx.await.unwrap();
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_all_sessions()
            .unwrap()
            .is_empty());
        assert!(state.peon.label_hint.read().unwrap().is_empty());
        assert!(state.peon.label_pending.read().unwrap().is_empty());
    }

    #[tokio::test]
    async fn creation_git_fields_match_listing_and_persisted_metadata() {
        let root = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(root.path()).unwrap();
        std::fs::write(root.path().join(".gitignore"), ".orkworks-test/\n").unwrap();
        std::fs::write(root.path().join("tracked.txt"), "one\ntwo\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".gitignore")).unwrap();
        index.add_path(Path::new("tracked.txt")).unwrap();
        let tree_id = index.write_tree().unwrap();
        index.write().unwrap();
        let signature = git2::Signature::now("Test", "test@example.invalid").unwrap();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "baseline",
            &repo.find_tree(tree_id).unwrap(),
            &[],
        )
        .unwrap();
        std::fs::write(root.path().join("tracked.txt"), "one\nchanged\nextra\n").unwrap();
        std::fs::write(root.path().join("new.txt"), "new\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let created = SessionApplication::new(state.clone())
            .create_session(git_creation_request(&state))
            .await
            .unwrap();
        let listed = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap()
            .into_iter()
            .find(|info| info.id == created.id)
            .unwrap();
        assert_eq!(created.cwd, root.path().display().to_string());
        assert_eq!(created.dirty, Some(true));
        assert_eq!(created.changed_files, Some(2));
        assert_eq!(
            created.line_changes,
            Some(git::LineChanges {
                additions: 3,
                deletions: 1
            })
        );
        assert_eq!(created.is_worktree, Some(false));
        assert_eq!(created.repo_root, listed.repo_root);
        assert_eq!(created.branch, listed.branch);
        assert_eq!(created.dirty, listed.dirty);
        assert_eq!(created.changed_files, listed.changed_files);
        assert_eq!(created.line_changes, listed.line_changes);
        assert_eq!(created.is_worktree, listed.is_worktree);
        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&created.id)
            .unwrap();
        assert_eq!(persisted.cwd, created.cwd);
        assert_eq!(persisted.repo_root, created.repo_root);
        assert_eq!(persisted.branch, created.branch);
        assert_eq!(persisted.dirty, created.dirty);
        assert_eq!(persisted.changed_files, created.changed_files);
        assert_eq!(persisted.is_worktree, created.is_worktree);
    }

    #[tokio::test]
    async fn creation_git_task_failure_precedes_admission() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let result = create_session_workflow(state.clone(), git_creation_request(&state), |_| {
            panic!("controlled Git detector failure")
        })
        .await;
        assert_eq!(
            result.unwrap_err(),
            SessionError::Internal("session Git detection task failed")
        );
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_all_sessions()
            .unwrap()
            .is_empty());
        assert!(state.peon.label_hint.read().unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn creation_rescans_a_changed_persistence_workspace_before_admission() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(new.path()).unwrap();
        std::fs::write(repo.path().join("info/exclude"), ".orkworks-test/\n").unwrap();
        std::fs::write(new.path().join("new.txt"), "new\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(old.path());
        let replacement = crate::test_support::test_app_state_with_workspace(new.path());
        let request = git_creation_request(&state);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let started_tx = Mutex::new(Some(started_tx));
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let creation = tokio::spawn(create_session_workflow(
            state.clone(),
            request,
            move |cwd| {
                if let Some(started_tx) = started_tx.lock().unwrap().take() {
                    started_tx.send(()).unwrap();
                    release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(2))
                        .unwrap();
                }
                git::detect(cwd)
            },
        ));
        started_rx.await.unwrap();
        *state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();
        release_tx.send(()).unwrap();
        let created = creation.await.unwrap().unwrap();
        assert_eq!(created.cwd, old.path().display().to_string());
        assert_eq!(created.repo_root, None);
        assert_eq!(created.line_changes, None);
        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&created.id)
            .unwrap();
        assert_eq!(persisted.workspace, new.path().display().to_string());
        assert_eq!(persisted.cwd, created.cwd);
        assert_eq!(
            PathBuf::from(persisted.repo_root.unwrap()),
            repo.workdir().unwrap().to_path_buf()
        );
        assert_eq!(persisted.dirty, Some(true));
        assert_eq!(persisted.changed_files, Some(1));
    }

    /// Manual measurement, deliberately excluded from routine CI assertions.
    #[tokio::test(flavor = "current_thread")]
    #[ignore = "large-worktree HTTP latency measurement for issue #729"]
    async fn measure_creation_git_scan_http_latency() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(root.path()).unwrap();
        std::fs::write(root.path().join(".gitignore"), ".orkworks-test/\n").unwrap();
        let content = "a moderately long line for a Git diff fixture\n".repeat(1500);
        for i in 0..24 {
            std::fs::write(root.path().join(format!("tracked-{i}.txt")), &content).unwrap();
        }
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        let tree_id = index.write_tree().unwrap();
        index.write().unwrap();
        let signature = git2::Signature::now("Test", "test@example.invalid").unwrap();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "baseline",
            &repo.find_tree(tree_id).unwrap(),
            &[],
        )
        .unwrap();
        for i in 0..24 {
            std::fs::write(
                root.path().join(format!("tracked-{i}.txt")),
                format!("{content}extra\n"),
            )
            .unwrap();
        }
        for i in 0..4096 {
            std::fs::write(root.path().join(format!("new-{i}.txt")), &content).unwrap();
        }
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let _ = git_creation_request(&state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let app = crate::build_router(state);
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let finished = Arc::new(AtomicBool::new(false));
        let observer_finished = finished.clone();
        let health_url = format!("{base_url}/health");
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let observer = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    let client = reqwest::Client::new();
                    client
                        .get(&health_url)
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap();
                    ready_tx.send(()).unwrap();
                    let mut latencies = vec![];
                    while !observer_finished.load(Ordering::SeqCst) {
                        let start = std::time::Instant::now();
                        client
                            .get(&health_url)
                            .send()
                            .await
                            .unwrap()
                            .error_for_status()
                            .unwrap();
                        latencies.push(start.elapsed().as_secs_f64() * 1000.0);
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                    latencies
                })
        });
        ready_rx.await.unwrap();
        let client = reqwest::Client::new();
        let mut create_latencies = vec![];
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let info: serde_json::Value = client
                .post(format!("{base_url}/sessions"))
                .json(&serde_json::json!({"harnessId":"opencode"}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(info["status"], "creating");
            assert_eq!(info["changedFiles"], 4120);
            create_latencies.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        finished.store(true, Ordering::SeqCst);
        // Keep serving the observer's last request before joining its OS thread.
        let health_latencies = tokio::task::spawn_blocking(move || observer.join().unwrap())
            .await
            .unwrap();
        server.abort();
        println!(
            "#729 current-thread HTTP measurement: 24 dirty tracked files + 4096 untracked files, ~265 MiB text"
        );
        println!("creation_ms={create_latencies:?}");
        println!(
            "health_samples={} health_max_ms={:.3}",
            health_latencies.len(),
            health_latencies.iter().copied().fold(0.0, f64::max)
        );
    }

    use super::*;

    #[test]
    fn records_agent_workflow_observation_through_application() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "agent-workflow-observation-application";
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&crate::test_support::test_session_metadata(
                id,
                "Agent observation",
                &root.path().display().to_string(),
                "running",
                "before",
                "before",
            ));

        let result = SessionApplication::new(state.clone()).record_agent_workflow_observation(
            id,
            "agent-key-1",
            crate::workflow_observations::ObservationCandidate {
                kind: crate::workflow_observations::ObservationKind::Obstacle,
                description: "The same command needed another retry".into(),
                evidence: "cargo test failed again".into(),
                problem_area: None,
                reported_impact: crate::workflow_observations::Impact::Medium,
                confidence: Some(0.1),
            },
        );

        let observation = match result.unwrap() {
            crate::workflow_observations::RecordOutcome::Accepted(observation) => observation,
            other => panic!("expected accepted observation, got {other:?}"),
        };
        assert_eq!(observation.session_id, id);
        assert_eq!(
            observation.source,
            crate::workflow_observations::ObservationSource::Agent
        );
        assert_eq!(observation.confidence, 0.9);
    }

    #[test]
    fn agent_workflow_observation_requires_active_workspace_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let candidate = crate::workflow_observations::ObservationCandidate {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "The command needed another retry".into(),
            evidence: "cargo test failed again".into(),
            problem_area: None,
            reported_impact: crate::workflow_observations::Impact::Medium,
            confidence: None,
        };

        let missing_session = SessionApplication::new(state.clone())
            .record_agent_workflow_observation("missing-session", "agent-key", candidate.clone());
        assert!(matches!(
            missing_session,
            Err(WorkflowObservationPersistenceError::SessionNotInWorkspace)
        ));

        *state.workspace.lock().unwrap() = None;
        let missing_workspace = SessionApplication::new(state).record_agent_workflow_observation(
            "missing-session",
            "agent-key",
            candidate,
        );
        assert!(matches!(
            missing_workspace,
            Err(WorkflowObservationPersistenceError::NoWorkspace)
        ));
    }

    #[test]
    fn records_peon_observations_with_stable_duplicate_keys() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "workflow-observation-application";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Workflow observation",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let range = PeonObservationOutputRange {
            runtime_instance_id: "runtime-a".into(),
            run_generation: 4,
            first_revision: 10,
            last_revision: 12,
        };
        let candidates = vec![peon::PeonWorkflowObservation {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "A command required an extra retry".into(),
            evidence: "retry output".into(),
            problem_area: Some("command retry".into()),
            reported_impact: crate::workflow_observations::Impact::Medium,
            confidence: 0.8,
        }];

        let captured_output = vec!["retry output".to_string()];

        let first = SessionApplication::new(state.clone())
            .record_peon_workflow_observations_for_test(
                id,
                Some(root.path()),
                &range,
                &captured_output,
                &candidates,
            );
        assert!(first.accepted_observation);
        assert!(first.output_range_completed);

        let duplicate = SessionApplication::new(state.clone())
            .record_peon_workflow_observations_for_test(
                id,
                Some(root.path()),
                &range,
                &captured_output,
                &candidates,
            );
        assert!(!duplicate.accepted_observation);
        assert!(duplicate.output_range_completed);
        let observations = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .workspace_observations()
            .unwrap();
        assert_eq!(observations.len(), 1);
        assert_eq!(
            observations[0].source,
            crate::workflow_observations::ObservationSource::Peon
        );
        assert_eq!(
            observations[0].problem_area.as_deref(),
            Some("command retry")
        );

        {
            let mut guard = state.workspace.lock().unwrap();
            let ws = guard.as_mut().unwrap();
            ws.metadata = metadata::MetadataStore::with_storage(
                &ws.metadata.root_path(),
                SessionStorage::ActivatedSql,
            );
        }
        let refused = SessionApplication::new(state.clone())
            .record_peon_workflow_observations_for_test(
                id,
                Some(root.path()),
                &range,
                &captured_output,
                &candidates,
            );
        assert!(!refused.accepted_observation);
        assert!(
            !refused.output_range_completed,
            "a refused record must not discard the captured output"
        );
    }

    #[test]
    fn drops_peon_observation_whose_evidence_is_not_in_the_captured_output() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "workflow-observation-ungrounded";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Workflow observation",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let range = PeonObservationOutputRange {
            runtime_instance_id: "runtime-a".into(),
            run_generation: 4,
            first_revision: 10,
            last_revision: 12,
        };
        // Reproduces recommendation-c96a57164037ba7d: a model-authored
        // "evidence" field naming a path that never appeared in what Peon
        // actually captured (a merged fragment of two unrelated hard-wrapped
        // terminal lines).
        let candidates = vec![peon::PeonWorkflowObservation {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "Found duplicate commits".into(),
            evidence: "docs/harness-capability-a-termin-markdown-design-review".into(),
            problem_area: Some("stale docs".into()),
            reported_impact: crate::workflow_observations::Impact::Medium,
            confidence: 0.6,
        }];
        let captured_output = vec![
            "docs/agents/decisions/2026-07-22-harness-capability-system-design.md".to_string(),
            "docs/superpowers/specs/2026-07-23-terminal-markdown-document-tabs-design.md"
                .to_string(),
        ];

        for captured_output in [
            captured_output,
            vec!["\x1b]0;docs/harness-capability-a-termin-markdown-design-review\x07".into()],
        ] {
            let result = SessionApplication::new(state.clone())
                .record_peon_workflow_observations_for_test(
                    id,
                    Some(root.path()),
                    &range,
                    &captured_output,
                    &candidates,
                );

            assert!(!result.accepted_observation);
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
    }

    #[test]
    fn persists_final_peon_scan_and_treats_duplicate_as_durable_without_acceptance() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "final-scan-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Final scan",
            &root.path().display().to_string(),
            "ending",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ending".into();
        metadata.lifecycle = "live".into();
        metadata.terminal_outcome = None;
        metadata.pending_terminal_status = Some("ended".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let candidate = peon::PeonWorkflowObservation {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "The final scan found a retry".into(),
            evidence: "retry output".into(),
            problem_area: None,
            reported_impact: crate::workflow_observations::Impact::Medium,
            confidence: 0.9,
        };
        let mut second_candidate = candidate.clone();
        second_candidate.description = "The final scan found another obstacle".into();
        second_candidate.evidence = "other final output".into();
        let scan = crate::providers::ProviderRunResult {
            inference: Some(peon::PeonInference {
                observed_status: Some("done".into()),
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
                workflow_observations: vec![candidate, second_candidate],
            }),
            observation: Some(crate::providers::ProviderObservation {
                provider_id: "provider-a".into(),
                provider_label: "Provider A".into(),
                provider_model: Some("model-a".into()),
                provider_state: "healthy".into(),
            }),
            attempts: vec![],
            runtime: std::collections::HashMap::new(),
        };

        let captured_output = vec!["retry output".to_string(), "other final output".to_string()];

        let first = SessionApplication::new(state.clone()).persist_final_peon_scan(
            id,
            7,
            Some(&scan),
            &captured_output,
        );
        assert!(first.should_finalize);
        assert!(first.observation_accepted);
        assert_eq!(first.metadata.unwrap().lifecycle_phase, "ending");

        let duplicate = SessionApplication::new(state.clone()).persist_final_peon_scan(
            id,
            7,
            Some(&scan),
            &captured_output,
        );
        assert!(duplicate.should_finalize);
        assert!(!duplicate.observation_accepted);
        let observations = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .workspace_observations()
            .unwrap();
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0].evidence, "retry output");
        assert_eq!(observations[1].evidence, "other final output");
    }

    #[test]
    fn drops_final_scan_observation_whose_evidence_is_not_in_the_captured_output() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "final-scan-ungrounded";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Final scan",
            &root.path().display().to_string(),
            "ending",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ending".into();
        metadata.lifecycle = "live".into();
        metadata.terminal_outcome = None;
        metadata.pending_terminal_status = Some("ended".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let candidate = peon::PeonWorkflowObservation {
            kind: crate::workflow_observations::ObservationKind::Obstacle,
            description: "Found duplicate commits".into(),
            evidence: "docs/harness-capability-a-termin-markdown-design-review".into(),
            problem_area: None,
            reported_impact: crate::workflow_observations::Impact::Medium,
            confidence: 0.6,
        };
        let scan = crate::providers::ProviderRunResult {
            inference: Some(peon::PeonInference {
                observed_status: Some("done".into()),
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
                workflow_observations: vec![candidate],
            }),
            observation: None,
            attempts: vec![],
            runtime: std::collections::HashMap::new(),
        };
        let captured_output = vec![
            "docs/agents/decisions/2026-07-22-harness-capability-system-design.md".to_string(),
            "docs/superpowers/specs/2026-07-23-terminal-markdown-document-tabs-design.md"
                .to_string(),
        ];

        for captured_output in [
            captured_output,
            vec!["\x1b]0;docs/harness-capability-a-termin-markdown-design-review\x07".into()],
        ] {
            let result = SessionApplication::new(state.clone()).persist_final_peon_scan(
                id,
                7,
                Some(&scan),
                &captured_output,
            );

            assert!(result.should_finalize);
            assert!(!result.observation_accepted);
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
    }

    #[test]
    fn persists_provider_context_for_final_scan_without_inference() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "final-scan-provider-only";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Final scan",
            &root.path().display().to_string(),
            "ending",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ending".into();
        metadata.lifecycle = "live".into();
        metadata.terminal_outcome = None;
        metadata.pending_terminal_status = Some("ended".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let scan = crate::providers::ProviderRunResult {
            inference: None,
            observation: Some(crate::providers::ProviderObservation {
                provider_id: "provider-a".into(),
                provider_label: "Provider A".into(),
                provider_model: None,
                provider_state: "degraded".into(),
            }),
            attempts: vec![],
            runtime: std::collections::HashMap::new(),
        };

        let result =
            SessionApplication::new(state.clone()).persist_final_peon_scan(id, 8, Some(&scan), &[]);
        assert!(result.should_finalize);
        assert!(!result.observation_accepted);
        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(persisted.provider_id.as_deref(), Some("provider-a"));
        assert_eq!(persisted.provider_state.as_deref(), Some("degraded"));
    }

    #[test]
    fn rejects_missing_or_ended_final_scan_sessions_before_writes() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let missing = SessionApplication::new(state.clone()).persist_final_peon_scan(
            "missing-final-scan",
            1,
            None,
            &[],
        );
        assert!(missing.should_finalize);
        assert!(!missing.observation_accepted);
        assert!(missing.metadata.is_none());

        let provider_scan = crate::providers::ProviderRunResult {
            inference: None,
            observation: Some(crate::providers::ProviderObservation {
                provider_id: "provider-missing-session".into(),
                provider_label: "Provider Missing Session".into(),
                provider_model: None,
                provider_state: "healthy".into(),
            }),
            attempts: vec![],
            runtime: std::collections::HashMap::new(),
        };
        let missing_with_provider = SessionApplication::new(state.clone()).persist_final_peon_scan(
            "missing-final-scan",
            2,
            Some(&provider_scan),
            &[],
        );
        assert!(missing_with_provider.should_finalize);
        assert!(!missing_with_provider.observation_accepted);
        assert!(missing_with_provider.metadata.is_none());

        let id = "ended-final-scan";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Ended scan",
            &root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let ended = SessionApplication::new(state).persist_final_peon_scan(id, 1, None, &[]);
        assert!(!ended.should_finalize);
        assert!(!ended.observation_accepted);
        assert_eq!(ended.metadata.unwrap().lifecycle_phase, "ended");
    }

    #[test]
    fn observation_key_binds_runtime_and_captured_range() {
        let first = peon_observation_key("runtime-a", "session", 2, 10, 12, 0);
        assert_eq!(
            first,
            peon_observation_key("runtime-a", "session", 2, 10, 12, 0)
        );
        assert_ne!(
            first,
            peon_observation_key("runtime-b", "session", 2, 10, 12, 0)
        );
        assert_ne!(
            first,
            peon_observation_key("runtime-a", "session", 2, 11, 12, 0)
        );
    }

    pub(super) fn attention_test_handle(id: &str, cwd: &std::path::Path) -> SessionHandle {
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        SessionHandle {
            info: crate::test_support::test_session_info(
                id,
                "Attention",
                cwd.display().to_string(),
                "running",
                "now",
            ),
            active_work_hook: false,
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
        }
    }

    #[tokio::test]
    async fn opencode_hook_valid_question_activates_after_durable_merge() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "opencode-valid-question";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "OpenCode",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("old question".into());
        meta.suggested_options = Some(vec!["old option".into()]);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness_id = Some("opencode".into());
        handle.info.needs_user_input = Some(true);
        handle.info.detected_question = Some("old question".into());
        handle.info.suggested_options = Some(vec!["old option".into()]);
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "opencode-test-token".into(),
        );

        let result = SessionApplication::new(state.clone())
            .report_attention(
                id,
                AttentionSignal {
                    status: "waiting_for_input".into(),
                    event: Some("question.asked".into()),
                    source: Some("opencode_hook".into()),
                    observed_at: Some("2026-09-26T12:00:00.123456Z".into()),
                    message: Some("OpenCode is asking for an answer".into()),
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    cwd: None,
                    hook_fingerprint: None,
                    report_token: Some("opencode-test-token".into()),
                },
            )
            .await;

        assert_eq!(result, Ok(()));
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.attention_source(), "agent");
        assert_eq!(stored.metadata_source, "process");
        assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
        assert!(stored.needs_user_input.is_none());
        assert!(stored.detected_question.is_none());
        assert!(stored.suggested_options.is_none());
        let sessions = state.sessions.lock().unwrap();
        let live = &sessions[id];
        assert!(live.active_work_hook);
        assert!(live.info.needs_user_input.is_none());
        assert!(live.info.detected_question.is_none());
        assert!(live.info.suggested_options.is_none());
    }

    #[tokio::test]
    async fn opencode_resolution_clears_only_its_current_prompt_summary() {
        for status in ["working", "idle"] {
            for (summary, source, newer, user_override, clear) in [
                (
                    "OpenCode is asking for an answer",
                    "agent",
                    false,
                    false,
                    true,
                ),
                (
                    "OpenCode is asking for a permission decision",
                    "agent",
                    false,
                    false,
                    true,
                ),
                (
                    "OpenCode needs an answer or permission decision",
                    "agent",
                    false,
                    false,
                    true,
                ),
                ("Running verification", "agent", false, false, false),
                (
                    "OpenCode is asking for an answer",
                    "peon",
                    false,
                    false,
                    false,
                ),
                (
                    "OpenCode is asking for an answer",
                    "agent",
                    true,
                    false,
                    false,
                ),
                (
                    "OpenCode is asking for an answer",
                    "agent",
                    false,
                    true,
                    false,
                ),
            ] {
                let root = tempfile::tempdir().unwrap();
                let id = "opencode-summary-resolution";
                let state = opencode_attention_state(root.path(), id);
                let app = SessionApplication::new(state.clone());
                let mut wait = opencode_attention_signal("question.asked", "waiting_for_input");
                wait.message = Some(summary.into());
                app.report_attention(id, wait).await.unwrap();
                {
                    let workspace = state.workspace.lock().unwrap();
                    let store = &workspace.as_ref().unwrap().metadata;
                    let mut meta = store.read_session(id).unwrap();
                    meta.provenance.summary_source = Some(source.into());
                    if newer {
                        meta.provenance.summary_observed_at = Some("2099-01-01T00:00:00Z".into());
                    }
                    if user_override {
                        meta.provenance.attention_source = Some("user".into());
                    }
                    store.write_session(&meta);
                }
                let mut resolved = opencode_attention_signal("question.replied", status);
                resolved.observed_at = Some("2026-09-26T12:00:01.123456Z".into());
                resolved.message = None;
                app.report_attention(id, resolved).await.unwrap();
                let workspace = state.workspace.lock().unwrap();
                let meta = workspace
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap();
                assert_eq!(
                    meta.summary.as_deref(),
                    if clear { None } else { Some(summary) }
                );
                if clear {
                    assert!(meta.provenance.summary_source.is_none());
                    assert!(meta.provenance.summary_confidence.is_none());
                    assert!(meta.provenance.summary_observed_at.is_none());
                    assert!(state.sessions.lock().unwrap()[id].info.summary.is_none());
                }
            }
        }
    }

    fn opencode_attention_state(root: &std::path::Path, id: &str) -> Arc<AppState> {
        let state = crate::test_support::test_app_state_with_workspace(root);
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "OpenCode",
            root.display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root);
        handle.info.harness_id = Some("opencode".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "opencode-test-token".into(),
        );
        state
    }

    fn opencode_attention_signal(event: &str, status: &str) -> AttentionSignal {
        AttentionSignal {
            status: status.into(),
            event: Some(event.into()),
            source: Some("opencode_hook".into()),
            report_token: Some("opencode-test-token".into()),
            observed_at: Some("2026-09-26T12:00:00.123456Z".into()),
            message: Some("new hook report".into()),
            plan_path: metadata::PlanPathUpdate::Unchanged,
            cwd: None,
            hook_fingerprint: None,
        }
    }

    #[tokio::test]
    async fn generic_attention_is_rejected_for_claude_and_copilot_before_activation() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let authority = crate::runtime::prompt_authority::registry();

        for harness in ["claude-code", "copilot"] {
            let id = format!("generic-attention-{harness}");
            let mut metadata = crate::test_support::test_session_metadata(
                &id,
                "Prompt hook session",
                &root.path().display().to_string(),
                "running",
                "before",
                "before",
            );
            metadata.harness = harness.into();
            metadata.lifecycle = "alive".into();
            metadata.lifecycle_phase = "active".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
            let mut handle = attention_test_handle(&id, root.path());
            handle.info.harness = Some(harness.into());
            handle.info.harness_id = Some(harness.into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            state.sessions.lock().unwrap().insert(id.clone(), handle);

            let result = application
                .report_attention(
                    &id,
                    AttentionSignal {
                        status: "waiting_for_input".into(),
                        event: None,
                        source: None,
                        report_token: None,
                        observed_at: None,
                        message: Some("source-less legacy wait".into()),
                        plan_path: metadata::PlanPathUpdate::Unchanged,
                        cwd: None,
                        hook_fingerprint: None,
                    },
                )
                .await;

            assert_eq!(result, Err(SessionError::EmptyBadRequest), "{harness}");
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&id)
                .unwrap();
            assert!(saved.observed_status.is_none(), "{harness}");
            authority.remove(&id);
        }
    }

    #[tokio::test]
    async fn opencode_hook_rejects_unverified_or_invalid_reports_without_mutation() {
        for case in [
            "missing_token",
            "wrong_token",
            "other_session_token",
            "wrong_harness",
            "ended",
            "missing_handle",
            "missing_session",
            "missing_observed_at",
            "malformed_observed_at",
            "invalid_status_for_event",
            "unknown_event",
        ] {
            let root = tempfile::tempdir().unwrap();
            let id = "opencode-invalid-report";
            let state = opencode_attention_state(root.path(), id);
            let mut signal = opencode_attention_signal("question.asked", "waiting_for_input");
            match case {
                "missing_token" => signal.report_token = None,
                "wrong_token" => signal.report_token = Some("wrong".into()),
                "other_session_token" => {
                    crate::runtime::terminal_runtime::set_workflow_report_token(
                        "other-opencode-session",
                        "other-token".into(),
                    );
                    signal.report_token = Some("other-token".into());
                }
                "wrong_harness" => {
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get_mut(id)
                        .unwrap()
                        .info
                        .harness_id = Some("claude-code".into())
                }
                "ended" => {
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get_mut(id)
                        .unwrap()
                        .info
                        .lifecycle = "ended".into();
                }
                "missing_handle" => {
                    state.sessions.lock().unwrap().remove(id);
                }
                "missing_session" => {
                    state.sessions.lock().unwrap().remove(id);
                    signal.report_token = Some("opencode-test-token".into());
                    crate::runtime::terminal_runtime::set_workflow_report_token(
                        "missing",
                        "opencode-test-token".into(),
                    );
                }
                "missing_observed_at" => signal.observed_at = None,
                "malformed_observed_at" => signal.observed_at = Some("invalid".into()),
                "invalid_status_for_event" => signal.status = "working".into(),
                "unknown_event" => signal.event = Some("session.deleted".into()),
                _ => unreachable!(),
            }
            let target_id = if case == "missing_session" {
                "missing"
            } else {
                id
            };
            let result = SessionApplication::new(state.clone())
                .report_attention(target_id, signal)
                .await;
            assert_eq!(result, Err(SessionError::EmptyBadRequest), "{case}");
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(stored.observed_status, None, "{case}");
            assert_eq!(stored.metadata_source, "process", "{case}");
            if let Some(handle) = state.sessions.lock().unwrap().get(id) {
                assert!(!handle.active_work_hook, "{case}");
                assert_eq!(handle.info.observed_status, None, "{case}");
            };
        }
    }

    #[tokio::test]
    async fn opencode_hook_stale_reports_do_not_activate() {
        for pre_input in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let id = "opencode-stale-report";
            let state = opencode_attention_state(root.path(), id);
            let timestamp = parse_hook_observed_at("2026-09-26T12:00:01.000000Z").unwrap();
            if pre_input {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(id)
                    .unwrap()
                    .runtime
                    .accepted_input_at = Some(timestamp);
            } else {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(id)
                    .unwrap()
                    .runtime
                    .last_hook_attention_at = Some(timestamp);
            }
            let result = SessionApplication::new(state.clone())
                .report_attention(
                    id,
                    opencode_attention_signal("session.step.started", "working"),
                )
                .await;
            assert_eq!(result, Ok(()));
            assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
            assert!(state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .observed_status
                .is_none());
        }
    }

    #[test]
    fn opencode_hook_merge_rechecks_accepted_input_under_final_lock() {
        let root = tempfile::tempdir().unwrap();
        let id = "opencode-input-race";
        let state = opencode_attention_state(root.path(), id);
        let runtime_identity = state.sessions.lock().unwrap()[id].runtime.identity();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .runtime
            .accepted_input_at =
            Some(parse_hook_observed_at("2026-09-26T12:00:01.000000Z").unwrap());

        let result =
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "waiting_for_input".into(),
                message: Some("stale question".into()),
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-09-26T12:00:02Z".into(),
                source: "agent".into(),
                confidence: 1.0,
                observed_at: Some(parse_hook_observed_at("2026-09-26T12:00:00.123456Z").unwrap()),
                hook_receipt_sequence: None,
                reject_stale_observed_at: true,
                update_hook_timestamp: true,
                clear_pending_work_signal: true,
                require_alive: true,
                activate_work_hook: true,
                opencode_authority: Some(OpenCodeReportAuthority {
                    harness: "opencode",
                    token: "opencode-test-token".into(),
                    runtime_identity,
                    attention_reason: None,
                }),
                debug_hint_mutation: None,
            });

        assert_eq!(result, Ok(metadata::AttentionMergeResult::Ignored));
        assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.metadata_source, "process");
        assert!(stored.observed_status.is_none());
    }

    #[test]
    fn opencode_hook_merge_rejects_rotated_token_or_replaced_runtime() {
        for replace_runtime in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let id = "opencode-rotated-authority";
            let state = opencode_attention_state(root.path(), id);
            let original_identity = state.sessions.lock().unwrap()[id].runtime.identity();
            if replace_runtime {
                let mut replacement = attention_test_handle(id, root.path());
                replacement.info.harness_id = Some("opencode".into());
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .insert(id.into(), replacement);
            } else {
                crate::runtime::terminal_runtime::set_workflow_report_token(id, "new-token".into());
            }

            let result = SessionApplication::new(state.clone()).apply_attention_signal(
                AttentionMergeSignal {
                    session_id: id.into(),
                    observed_status: "waiting_for_input".into(),
                    message: Some("old runtime question".into()),
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    timestamp: "2026-09-26T12:00:02Z".into(),
                    source: "agent".into(),
                    confidence: 1.0,
                    observed_at: Some(
                        parse_hook_observed_at("2026-09-26T12:00:00.123456Z").unwrap(),
                    ),
                    hook_receipt_sequence: None,
                    reject_stale_observed_at: true,
                    update_hook_timestamp: true,
                    clear_pending_work_signal: true,
                    require_alive: true,
                    activate_work_hook: true,
                    opencode_authority: Some(OpenCodeReportAuthority {
                        harness: "opencode",
                        token: "opencode-test-token".into(),
                        runtime_identity: original_identity,
                        attention_reason: None,
                    }),
                    debug_hint_mutation: None,
                },
            );

            assert_eq!(
                result,
                Err(SessionError::EmptyBadRequest),
                "replace_runtime={replace_runtime}"
            );
            assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(stored.metadata_source, "process");
            assert!(stored.observed_status.is_none());
        }
    }

    #[tokio::test]
    async fn opencode_hook_failed_persistence_does_not_activate() {
        let root = tempfile::tempdir().unwrap();
        let id = "opencode-persist-failure";
        let state = opencode_attention_state(root.path(), id);
        std::fs::create_dir_all(
            root.path()
                .join(".orkworks-test/sessions/opencode-persist-failure.json.write-blocked"),
        )
        .unwrap();

        let result = SessionApplication::new(state.clone())
            .report_attention(
                id,
                opencode_attention_signal("session.step.started", "working"),
            )
            .await;

        assert_eq!(
            result,
            Err(SessionError::Internal("application operation failed"))
        );
        assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.metadata_source, "process");
        assert!(stored.observed_status.is_none());
    }

    #[tokio::test]
    async fn opencode_hook_checkpoint_failure_restores_durable_and_live_attention() {
        let root = tempfile::tempdir().unwrap();
        let id = "opencode-checkpoint-failure";
        let state = opencode_attention_state(root.path(), id);
        let events_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .events_dir();
        std::fs::write(events_dir, "not a directory").unwrap();

        let result = SessionApplication::new(state.clone())
            .report_attention(
                id,
                opencode_attention_signal("question.asked", "waiting_for_input"),
            )
            .await;

        assert_eq!(
            result,
            Err(SessionError::Internal("application operation failed"))
        );
        assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
        assert!(state.sessions.lock().unwrap()[id]
            .info
            .observed_status
            .is_none());
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.metadata_source, "process");
        assert!(stored.observed_status.is_none());
    }

    #[tokio::test]
    async fn opencode_hook_activation_blocks_later_untagged_agent_report() {
        let root = tempfile::tempdir().unwrap();
        let id = "opencode-authority";
        let state = opencode_attention_state(root.path(), id);
        let application = SessionApplication::new(state.clone());
        let mut generic = opencode_attention_signal("question.asked", "waiting_for_input");
        generic.source = None;
        generic.event = None;
        generic.report_token = None;
        generic.observed_at = None;
        application.report_attention(id, generic).await.unwrap();
        assert!(!state.sessions.lock().unwrap()[id].active_work_hook);
        application
            .report_attention(
                id,
                opencode_attention_signal("session.step.started", "working"),
            )
            .await
            .unwrap();
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
        let mut late_generic = opencode_attention_signal("question.asked", "waiting_for_input");
        late_generic.source = None;
        late_generic.event = None;
        late_generic.report_token = None;
        late_generic.observed_at = None;
        application
            .report_attention(id, late_generic)
            .await
            .unwrap();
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
        assert_eq!(stored.attention_source(), "agent");
        assert_eq!(stored.metadata_source, "process");
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("working")
        );
    }

    #[tokio::test]
    async fn opencode_hook_session_created_idle_activates_and_event_matrix_is_exact() {
        let root = tempfile::tempdir().unwrap();
        let id = "opencode-created";
        let state = opencode_attention_state(root.path(), id);
        let application = SessionApplication::new(state.clone());
        application
            .report_attention(id, opencode_attention_signal("session.capture", "idle"))
            .await
            .unwrap();
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .observed_status
                .as_deref(),
            Some("idle")
        );

        for (event, allowed) in [
            ("session.capture", vec!["idle"]),
            ("session.step.started", vec!["working"]),
            ("session.execution.succeeded", vec!["idle"]),
            ("session.execution.failed", vec!["idle"]),
            ("session.execution.interrupted", vec!["idle"]),
            ("permission.asked", vec!["waiting_for_input"]),
            ("question.asked", vec!["waiting_for_input"]),
            ("form.created", vec!["waiting_for_input"]),
            ("form.replied", vec!["waiting_for_input", "working", "idle"]),
            (
                "form.cancelled",
                vec!["waiting_for_input", "working", "idle"],
            ),
            (
                "permission.replied",
                vec!["waiting_for_input", "working", "idle"],
            ),
            (
                "question.replied",
                vec!["waiting_for_input", "working", "idle"],
            ),
            (
                "question.rejected",
                vec!["waiting_for_input", "working", "idle"],
            ),
        ] {
            for status in ["idle", "working", "waiting_for_input", "blocked"] {
                assert_eq!(
                    opencode_event_allows_status(event, status),
                    allowed.contains(&status),
                    "{event}/{status}"
                );
            }
        }
        // V1 event names are dead under the V2-only reporter: they must not
        // re-enter the matrix.
        assert!(!opencode_event_allows_status("session.created", "idle"));
        assert!(!opencode_event_allows_status("session.idle", "idle"));
        assert!(!opencode_event_allows_status("session.status", "working"));
        assert!(!opencode_event_allows_status("session.deleted", "idle"));
    }

    fn antigravity_attention_state(
        root: &std::path::Path,
        id: &str,
        harness: &str,
    ) -> Arc<AppState> {
        let state = crate::test_support::test_app_state_with_workspace(root);
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Antigravity",
            root.display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = harness.into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root);
        handle.info.harness_id = Some(harness.into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "antigravity-test-token".into(),
        );
        state
    }

    fn antigravity_attention_signal(event: &str, status: &str) -> AttentionSignal {
        AttentionSignal {
            status: status.into(),
            event: Some(event.into()),
            source: Some("antigravity_hook".into()),
            report_token: Some("antigravity-test-token".into()),
            observed_at: Some("2026-11-20T12:00:00.123456Z".into()),
            message: None,
            plan_path: metadata::PlanPathUpdate::Unchanged,
            cwd: None,
            hook_fingerprint: None,
        }
    }

    fn stored_observed_status(state: &AppState, id: &str) -> Option<String> {
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .observed_status
    }

    #[tokio::test]
    async fn antigravity_hook_reports_work_then_idle_and_takes_attention_authority() {
        let root = tempfile::tempdir().unwrap();
        let id = "antigravity-turn";
        let state = antigravity_attention_state(root.path(), id, "antigravity");
        let application = SessionApplication::new(state.clone());
        assert!(!state.sessions.lock().unwrap()[id].active_work_hook);

        application
            .report_attention(id, antigravity_attention_signal("PreInvocation", "working"))
            .await
            .unwrap();
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
        assert_eq!(
            stored_observed_status(&state, id).as_deref(),
            Some("working")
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
        assert_eq!(stored.attention_source(), "agent");

        // Hook receipts are ordered by `observedAt`; an equal stamp is stale.
        let mut stop = antigravity_attention_signal("Stop", "idle");
        stop.observed_at = Some("2026-11-20T12:00:01.123456Z".into());
        application.report_attention(id, stop).await.unwrap();
        assert_eq!(stored_observed_status(&state, id).as_deref(), Some("idle"));
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn antigravity_event_matrix_is_exact_and_not_shared_with_opencode() {
        for (event, allowed) in [("PreInvocation", "working"), ("Stop", "idle")] {
            for status in ["idle", "working", "waiting_for_input", "blocked"] {
                assert_eq!(
                    hook_event_allows_status("antigravity", event, status),
                    status == allowed,
                    "{event}/{status}"
                );
                assert!(
                    !hook_event_allows_status("opencode", event, status),
                    "{event}/{status}"
                );
            }
        }
        // Session identity and tool/post events never carry attention: Needs
        // You is not a hook signal, and PreToolUse output steers permissions.
        for event in [
            "SessionStart",
            "PostInvocation",
            "PreToolUse",
            "PostToolUse",
        ] {
            for status in ["idle", "working", "waiting_for_input"] {
                assert!(
                    !hook_event_allows_status("antigravity", event, status),
                    "{event}/{status}"
                );
            }
        }
        assert!(!hook_event_allows_status(
            "antigravity",
            "session.step.started",
            "working"
        ));
        assert!(hook_event_allows_status(
            "opencode",
            "session.step.started",
            "working"
        ));
    }

    #[tokio::test]
    async fn antigravity_hook_rejects_unverified_or_cross_harness_reports_without_mutation() {
        for case in [
            "missing_token",
            "wrong_token",
            "other_session_token",
            "opencode_session",
            "ended",
            "missing_observed_at",
            "malformed_observed_at",
            "invalid_status_for_event",
            "unknown_event",
            "opencode_source_on_antigravity_session",
        ] {
            let root = tempfile::tempdir().unwrap();
            let id = "antigravity-invalid-report";
            let harness = if case == "opencode_session" {
                "opencode"
            } else {
                "antigravity"
            };
            let state = antigravity_attention_state(root.path(), id, harness);
            let mut signal = antigravity_attention_signal("PreInvocation", "working");
            match case {
                "missing_token" => signal.report_token = None,
                "wrong_token" => signal.report_token = Some("wrong".into()),
                "other_session_token" => {
                    crate::runtime::terminal_runtime::set_workflow_report_token(
                        "other-antigravity-session",
                        "other-token".into(),
                    );
                    signal.report_token = Some("other-token".into());
                }
                "opencode_session" => {}
                "ended" => {
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get_mut(id)
                        .unwrap()
                        .info
                        .lifecycle = "ended".into();
                }
                "missing_observed_at" => signal.observed_at = None,
                "malformed_observed_at" => signal.observed_at = Some("invalid".into()),
                "invalid_status_for_event" => signal.status = "idle".into(),
                "unknown_event" => signal.event = Some("PreToolUse".into()),
                "opencode_source_on_antigravity_session" => {
                    signal = opencode_attention_signal("session.step.started", "working");
                    signal.report_token = Some("antigravity-test-token".into());
                }
                _ => unreachable!(),
            }
            let result = SessionApplication::new(state.clone())
                .report_attention(id, signal)
                .await;
            assert_eq!(result, Err(SessionError::EmptyBadRequest), "{case}");
            assert_eq!(stored_observed_status(&state, id), None, "{case}");
            let sessions = state.sessions.lock().unwrap();
            assert!(!sessions[id].active_work_hook, "{case}");
            assert_eq!(sessions[id].info.observed_status, None, "{case}");
        }
    }

    fn usage_limit_test_state(id: &str) -> Arc<AppState> {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let mut handle = attention_test_handle(id, root.path());
        handle.capacity.at_usage_limit_latched = true;
        handle.capacity.output_lines_seen = 7;
        handle.capacity.scan_bytes_seen = 11;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        state
    }

    #[test]
    fn arm_usage_limit_recheck_captures_current_origin() {
        let state = usage_limit_test_state("arm-usage-limit");

        SessionApplication::new(state.clone()).arm_usage_limit_recheck("arm-usage-limit");

        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get("arm-usage-limit")
                .unwrap()
                .capacity
                .resume_scan_origin,
            Some((7, 11))
        );
    }

    #[test]
    fn arm_usage_limit_recheck_does_not_overwrite_existing_origin() {
        let state = usage_limit_test_state("arm-once");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("arm-once")
            .unwrap()
            .capacity
            .resume_scan_origin = Some((1, 2));

        SessionApplication::new(state.clone()).arm_usage_limit_recheck("arm-once");

        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get("arm-once")
                .unwrap()
                .capacity
                .resume_scan_origin,
            Some((1, 2))
        );
    }

    #[test]
    fn arm_usage_limit_recheck_skips_pending_capacity_check() {
        let state = usage_limit_test_state("arm-pending");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("arm-pending")
            .unwrap()
            .capacity
            .capacity_check_pending = true;

        SessionApplication::new(state.clone()).arm_usage_limit_recheck("arm-pending");

        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get("arm-pending")
                .unwrap()
                .capacity
                .resume_scan_origin,
            None
        );
    }

    #[test]
    fn arm_usage_limit_recheck_skips_unlatched_session() {
        let state = usage_limit_test_state("arm-unlatched");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("arm-unlatched")
            .unwrap()
            .capacity
            .at_usage_limit_latched = false;

        SessionApplication::new(state.clone()).arm_usage_limit_recheck("arm-unlatched");

        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get("arm-unlatched")
                .unwrap()
                .capacity
                .resume_scan_origin,
            None
        );
    }

    #[test]
    fn arm_usage_limit_recheck_missing_session_is_noop() {
        let state = usage_limit_test_state("arm-present");

        SessionApplication::new(state.clone()).arm_usage_limit_recheck("arm-missing");

        assert!(state.sessions.lock().unwrap().get("arm-missing").is_none());
    }

    #[test]
    fn apply_idle_timeout_projects_idle_after_persisted_working_gate() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-timeout-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Idle timeout",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        SessionApplication::new(state.clone()).apply_idle_timeout(id, None);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.observed_status.as_deref(), Some("idle"));
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn apply_idle_timeout_rechecks_lifecycle_and_live_authority_before_mutating() {
        for (case, metadata_phase, live_phase, hook, codex, live_status) in [
            (
                "persisted-ending",
                "ending",
                Some("active"),
                false,
                false,
                "working",
            ),
            (
                "persisted-ended",
                "ended",
                Some("active"),
                false,
                false,
                "working",
            ),
            (
                "metadata-only-ended",
                "ended",
                None,
                false,
                false,
                "working",
            ),
            (
                "live-ending",
                "active",
                Some("ending"),
                false,
                false,
                "working",
            ),
            (
                "live-ended",
                "active",
                Some("ended"),
                false,
                false,
                "working",
            ),
            (
                "hook-activated",
                "active",
                Some("active"),
                true,
                false,
                "working",
            ),
            (
                "codex-activated",
                "active",
                Some("active"),
                false,
                true,
                "working",
            ),
            (
                "live-specific",
                "active",
                Some("active"),
                false,
                false,
                "capped",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = format!("idle-recheck-{case}");
            let mut meta = crate::test_support::test_session_metadata(
                &id,
                "Idle recheck",
                &root.path().display().to_string(),
                if metadata_phase == "ended" {
                    "ended"
                } else {
                    "running"
                },
                "before",
                "before",
            );
            meta.lifecycle_phase = metadata_phase.into();
            meta.lifecycle = match metadata_phase {
                "ending" => "stopping",
                "ended" => "dead",
                _ => "alive",
            }
            .into();
            meta.observed_status = Some("working".into());
            meta.provenance.attention_source = Some("process".into());
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
            if let Some(phase) = live_phase {
                let mut handle = attention_test_handle(&id, root.path());
                handle.info.lifecycle_phase = phase.into();
                handle.info.lifecycle = match phase {
                    "ending" => "stopping",
                    "ended" => "dead",
                    _ => "alive",
                }
                .into();
                handle.info.observed_status = Some(live_status.into());
                handle.active_work_hook = hook;
                handle.runtime.terminal_status_active = codex;
                state.sessions.lock().unwrap().insert(id.clone(), handle);
            }
            let before = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .try_read_revisioned_session(&id)
                .unwrap()
                .unwrap();
            let live_before = state
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .map(|handle| serde_json::to_value(&handle.info).unwrap());

            SessionApplication::new(state.clone()).apply_idle_timeout(&id, None);

            let after = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .try_read_revisioned_session(&id)
                .unwrap()
                .unwrap();
            assert_eq!(
                after.revision, before.revision,
                "{case}: rejected idle must not replace metadata"
            );
            assert_eq!(
                serde_json::to_value(after.metadata).unwrap(),
                serde_json::to_value(before.metadata).unwrap(),
                "{case}"
            );
            let live_after = state
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .map(|handle| serde_json::to_value(&handle.info).unwrap());
            assert_eq!(
                live_after, live_before,
                "{case}: rejected idle must not change the live mirror"
            );
        }
    }

    #[test]
    fn apply_idle_timeout_cannot_apply_a_selection_from_a_replaced_runtime() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-replaced-runtime";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Replacement",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let selected = attention_test_handle(id, root.path());
        let selected_generation = selected.runtime.run_generation();
        let replacement = attention_test_handle(id, root.path());
        assert_ne!(selected_generation, replacement.runtime.run_generation());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), replacement);

        SessionApplication::new(state.clone()).apply_idle_timeout(id, Some(selected_generation));

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_ne!(stored.observed_status.as_deref(), Some("idle"));
        assert_ne!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn apply_idle_timeout_preserves_active_prompt_authority_working_state() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-timeout-active-prompt-authority";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Active prompt authority",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.observed_status = Some("working".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.observed_status = Some("working".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "idle-authority-generation",
            Some("native"),
        );
        assert!(authority.activate(id, "claude-code", "idle-authority-generation", "native"));

        SessionApplication::new(state.clone()).apply_idle_timeout(id, None);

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
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("working")
        );
        authority.remove(id);
    }

    #[test]
    fn apply_idle_timeout_persists_idle_for_metadata_only_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-timeout-orphan";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Orphaned idle timeout",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        SessionApplication::new(state.clone()).apply_idle_timeout(id, None);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.observed_status.as_deref(), Some("idle"));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[test]
    fn apply_idle_timeout_skips_specific_persisted_state() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-timeout-specific";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Specific state",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.observed_status = Some("capped".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        SessionApplication::new(state.clone()).apply_idle_timeout(id, None);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.observed_status.as_deref(), Some("capped"));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.observed_status,
            None
        );
    }

    #[test]
    fn apply_idle_timeout_does_not_project_when_persist_fails() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "idle-timeout-write-failure";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Write failure",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        let sessions_dir = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&metadata);
            store.sessions_dir()
        };
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        SessionApplication::new(state.clone()).apply_idle_timeout(id, None);

        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_ne!(persisted.observed_status.as_deref(), Some("idle"));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.observed_status,
            None
        );
    }

    #[test]
    fn apply_idle_timeout_ignores_missing_workspace_or_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        application.apply_idle_timeout("missing", None);
        *state.workspace.lock().unwrap() = None;
        application.apply_idle_timeout("missing", None);
    }

    #[test]
    fn opening_a_workspace_returns_its_application_snapshot() {
        let storage = tempfile::tempdir().unwrap();
        let metadata_root = storage.path().join("workspace-metadata");
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let identity = WorkspaceIdentity::resolve(root.path()).unwrap();

        let snapshot = application
            .open_workspace_inner(identity, None, None, Some(&metadata_root))
            .unwrap();

        assert_eq!(
            snapshot.canonical_path,
            std::fs::canonicalize(root.path())
                .unwrap()
                .display()
                .to_string()
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .root_path(),
            metadata_root
        );
    }

    #[test]
    fn workspace_snapshot_fixture_survives_unrelated_home_guard_panic() {
        const CHILD: &str = "ORKWORKS_WORKSPACE_SNAPSHOT_PANIC_FIXTURE";
        const COMPLETE: &str = "workspace snapshot isolation complete";
        if std::env::var_os(CHILD).is_some() {
            let original_home = std::env::var_os("HOME");
            let home = tempfile::tempdir().unwrap();
            let failure = std::panic::catch_unwind(|| {
                let _home = crate::test_support::FakeHome::set(home.path());
                panic!("intentional unrelated fixture failure");
            });
            assert_eq!(
                failure.unwrap_err().downcast_ref::<&str>().copied(),
                Some("intentional unrelated fixture failure")
            );
            assert_eq!(std::env::var_os("HOME"), original_home);

            for (stage, run) in [
                (
                    "snapshot",
                    opening_a_workspace_returns_its_application_snapshot as fn(),
                ),
                (
                    "orphan-recovery",
                    opening_a_workspace_recovers_orphans_and_preserves_live_and_ended_sessions
                        as fn(),
                ),
                (
                    "lease-conflict",
                    open_workspace_rejects_another_sidecar_before_orphan_reconciliation as fn(),
                ),
                (
                    "harness-normalization",
                    opening_a_workspace_normalizes_harnesses_once_and_reports_cleanup_keys
                        as fn(),
                ),
            ] {
                println!("workspace snapshot isolation stage: {stage}");
                run();
            }
            println!("{COMPLETE}");
            return;
        }

        // Poison only the child's HOME lock; the ordinary test process and
        // other fixtures must never inherit the deliberate panic.
        let home = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session_application::tests::workspace_snapshot_fixture_survives_unrelated_home_guard_panic",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("HOME", home.path())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("workspace snapshot isolation child timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let last_stage = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("workspace snapshot isolation stage: "))
            .filter(|stage| {
                matches!(
                    *stage,
                    "snapshot" | "orphan-recovery" | "lease-conflict" | "harness-normalization"
                )
            })
            .last()
            .unwrap_or("not-entered");
        assert!(
            output.status.success() && stdout.contains(COMPLETE),
            "workspace snapshot isolation child did not complete (stage: {last_stage}): {}",
            output.status
        );
    }

    #[test]
    fn opening_a_workspace_recovers_orphans_and_preserves_live_and_ended_sessions() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let global_dir =
            crate::workspace_runtime::fixture_workspace_metadata_dir(home.path(), root.path());
        let store = metadata::MetadataStore::new(&global_dir);
        for (id, status) in [
            ("orphan-running", "running"),
            ("orphan-creating", "creating"),
            ("live", "running"),
            ("finished", "ended"),
        ] {
            let session = crate::test_support::test_session_metadata(
                id,
                id,
                root.path().display().to_string(),
                status,
                "before",
                "before",
            );
            store.write_session(&session);
        }
        let live_before = serde_json::to_value(store.read_session("live").unwrap()).unwrap();
        let ended_before = serde_json::to_value(store.read_session("finished").unwrap()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let handle = attention_test_handle("live", root.path());
        assert!(handle.info.has_live_runtime());
        state.sessions.lock().unwrap().insert("live".into(), handle);
        let application = SessionApplication::new(state);

        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();

        for id in ["orphan-running", "orphan-creating"] {
            let session = store.read_session(id).unwrap();
            assert_eq!(session.status, "ended");
            assert_eq!(session.lifecycle, "dead");
            assert_eq!(session.connectivity, "offline");
            assert_eq!(session.terminal_outcome.as_deref(), Some("ended"));
        }
        assert_eq!(
            serde_json::to_value(store.read_session("live").unwrap()).unwrap(),
            live_before
        );
        assert_eq!(
            serde_json::to_value(store.read_session("finished").unwrap()).unwrap(),
            ended_before
        );

        // Reopening reuses the retained lease and leaves the recovered records alone.
        let session_snapshot = || {
            let mut sessions = store.read_all_sessions().unwrap();
            sessions.sort_by(|a, b| a.id.cmp(&b.id));
            serde_json::to_value(sessions).unwrap()
        };
        let recovered_before = session_snapshot();
        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        assert_eq!(session_snapshot(), recovered_before);
    }

    #[test]
    fn open_workspace_rejects_another_sidecar_before_orphan_reconciliation() {
        let home = tempfile::tempdir().unwrap();
        {
            let root = tempfile::tempdir().unwrap();
            let global_dir =
                crate::workspace_runtime::fixture_workspace_metadata_dir(home.path(), root.path());
            let metadata = metadata::MetadataStore::new(&global_dir);
            let mut session = crate::test_support::test_session_metadata(
                "workspace-lease-session",
                "Lease session",
                &root.path().display().to_string(),
                "running",
                "before",
                "before",
            );
            session.lifecycle_phase = "active".into();
            session.lifecycle = "alive".into();
            session.connectivity = "online".into();
            session.terminal_outcome = None;
            metadata.write_session(&session);
            let _existing_lease =
                crate::workspace_runtime::WorkspaceLease::acquire(&global_dir).unwrap();

            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let result = SessionApplication::new(state)
                .open_workspace(root.path().to_path_buf(), home.path());

            assert!(matches!(result, Err(SessionError::Conflict)));
            assert_eq!(
                metadata.read_session(&session.id).unwrap().status,
                "running"
            );
            assert_eq!(
                metadata.read_session(&session.id).unwrap().lifecycle,
                "alive"
            );
        }
    }

    #[test]
    fn open_workspace_refuses_storage_cutover_evidence_before_any_write() {
        for name in [
            "format.json",
            "format.json.tmp",
            "session-store",
            "restore-fence.json",
            "restore-fence.json.tmp",
        ] {
            let home = tempfile::tempdir().unwrap();
            let root = tempfile::tempdir().unwrap();
            // A legacy in-repository store proves that migration did not run.
            let old = root.path().join(".orkworks");
            std::fs::create_dir_all(old.join("sessions")).unwrap();
            std::fs::write(old.join("workspace.json"), "{}").unwrap();
            std::fs::write(old.join("sessions/stale.json"), "{}").unwrap();
            let global_dir =
                crate::workspace_runtime::fixture_workspace_metadata_dir(home.path(), root.path());
            std::fs::create_dir_all(&global_dir).unwrap();
            if name == "session-store" {
                std::fs::create_dir(global_dir.join(name)).unwrap();
            } else {
                std::fs::write(global_dir.join(name), "{}").unwrap();
            }

            let current = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(current.path());
            let result = SessionApplication::new(state.clone())
                .open_workspace(root.path().to_path_buf(), home.path());

            assert!(
                matches!(
                    result,
                    Err(SessionError::Internal(
                        "workspace storage requires a compatible OrkWorks version or recovery"
                    ))
                ),
                "{name}"
            );
            let mut entries = std::fs::read_dir(&global_dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|entry| entry != ".sidecar.lock")
                .collect::<Vec<_>>();
            entries.sort();
            assert_eq!(entries, [name], "{name}");
            // A refused switch keeps the workspace that was already open.
            assert_eq!(
                state.workspace.lock().unwrap().as_ref().unwrap().path,
                current.path(),
                "{name}"
            );
            // The refusal must not strand the lease for a compatible sidecar.
            assert!(
                crate::workspace_runtime::WorkspaceLease::acquire(&global_dir).is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn opening_a_workspace_normalizes_harnesses_once_and_reports_cleanup_keys() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        SessionApplication::new(state.clone())
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_workspace_memory(&metadata::WorkspaceMemory {
                last_active_session_id: Some("remembered-session".into()),
                last_active_at: Some("2026-11-09T00:00:00Z".into()),
                active_harness_ids: vec![
                    "retired-custom".into(),
                    "aider".into(),
                    "gemini".into(),
                    "gh-copilot".into(),
                    "codex".into(),
                    "copilot".into(),
                    "generic-shell".into(),
                    "generic-shell".into(),
                    "gemini".into(),
                    "gh-copilot".into(),
                ],
                active_harness_revision: 7,
            });

        let snapshot = SessionApplication::new(state.clone())
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();

        assert_eq!(
            snapshot.active_harness_ids,
            vec!["copilot", "codex", "generic-shell"]
        );
        assert_eq!(
            snapshot.last_active_session_id.as_deref(),
            Some("remembered-session")
        );
        assert_eq!(
            snapshot
                .integration_cleanup_keys
                .iter()
                .map(|key| key.adapter_id.as_str())
                .collect::<Vec<_>>(),
            vec!["copilot", "gemini"]
        );
        assert_eq!(snapshot.active_harness_revision, 8);
        let memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert_eq!(
            memory.active_harness_ids,
            vec!["copilot", "codex", "generic-shell"]
        );
        assert_eq!(memory.active_harness_revision, 8);
        assert_eq!(
            memory.last_active_session_id.as_deref(),
            Some("remembered-session")
        );
        assert_eq!(
            memory.last_active_at.as_deref(),
            Some("2026-11-09T00:00:00Z")
        );

        let reopened = SessionApplication::new(state.clone())
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        assert_eq!(reopened.active_harness_ids, snapshot.active_harness_ids);
        assert_eq!(reopened.active_harness_revision, 8);
        assert!(reopened.integration_cleanup_keys.is_empty());
        let unchanged = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert_eq!(
            serde_json::to_value(unchanged).unwrap(),
            serde_json::to_value(memory).unwrap()
        );
    }

    #[test]
    fn complete_session_ending_application_projects_pending_status_and_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "complete-ending-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Ending",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle = "stopping".into();
        metadata.lifecycle_phase = "ending".into();
        metadata.pending_terminal_status = Some("killed".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut handle = attention_test_handle(id, root.path());
        handle.info.created_at = metadata.created_at.clone();
        handle.info.lifecycle_phase = "ending".into();
        handle.resume_in_progress = true;
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let snapshot = metadata::ObservedStatusSnapshotMetadata {
            attention_origin: None,
            value: Some("blocked".into()),
            source: "peon".into(),
            confidence: Some(0.91),
            observed_at: Some("after".into()),
        };
        assert!(
            SessionApplication::new(state.clone()).complete_session_ending(
                id,
                generation,
                snapshot.clone(),
                "error",
            )
        );

        let live = state.sessions.lock().unwrap()[id].info.clone();
        assert_eq!(live.status, "killed");
        assert_eq!(live.lifecycle_phase, "ended");
        assert_eq!(live.connectivity.as_deref(), Some("offline"));
        assert_eq!(live.final_observed_status.as_deref(), Some("blocked"));
        assert!(!state.sessions.lock().unwrap()[id].resume_in_progress);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_terminal_size(id),
            Some((
                crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
            )),
            "the final terminal grid must be durable before the session is published as ended"
        );
        assert_eq!(stored.pending_terminal_status, None);
        assert_eq!(stored.final_observed_status_snapshot, Some(snapshot));
    }

    #[test]
    fn complete_session_ending_preserves_ending_on_write_failure_and_can_retry() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "ending-write-retry";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Ending retry",
            &root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "stopping".into();
        meta.lifecycle_phase = "ending".into();
        meta.pending_terminal_status = Some("ended".into());
        let sessions_dir = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&meta);
            store.sessions_dir()
        };
        let mut handle = attention_test_handle(id, root.path());
        handle.info.created_at = meta.created_at.clone();
        handle.info.lifecycle = "stopping".into();
        handle.info.lifecycle_phase = "ending".into();
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let temporary_record = sessions_dir.join(format!("{id}.json.write-blocked"));
        std::fs::create_dir_all(&temporary_record).unwrap();
        let application = SessionApplication::new(state.clone());
        let snapshot = metadata::canonical_null_snapshot("recovery", Some("now".into()));

        assert!(!application.complete_session_ending(id, generation, snapshot.clone(), "ended"));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.lifecycle_phase,
            "ending"
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .lifecycle_phase,
            "ending"
        );

        std::fs::remove_dir(&temporary_record).unwrap();
        assert!(application.complete_session_ending(id, generation, snapshot, "ended"));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.lifecycle_phase,
            "ended"
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .lifecycle_phase,
            "ended"
        );
    }

    #[test]
    fn complete_session_ending_application_uses_fallback_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "complete-ending-no-workspace";
        let mut handle = attention_test_handle(id, root.path());
        handle.info.lifecycle_phase = "ending".into();
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        *state.workspace.lock().unwrap() = None;

        assert!(
            SessionApplication::new(state.clone()).complete_session_ending(
                id,
                generation,
                metadata::canonical_null_snapshot("recovery", None),
                "error",
            )
        );

        let live = state.sessions.lock().unwrap()[id].info.clone();
        assert_eq!(live.status, "error");
        assert_eq!(live.lifecycle_phase, "ended");
        assert_eq!(live.terminal_outcome.as_deref(), Some("error"));
    }

    #[test]
    fn resume_handle_conflicts_for_metadata_pid_attachment_and_claim() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = attention_test_handle("resume-stale-predicate", dir.path());
        handle.info.lifecycle_phase = "active".into();
        let mut session_pids = std::collections::HashMap::new();

        assert!(resume_handle_conflicts(
            &handle,
            false,
            session_pids.contains_key("resume-stale-predicate"),
        ));
        session_pids.insert("resume-stale-predicate".to_string(), 42);
        assert!(resume_handle_conflicts(
            &handle,
            false,
            session_pids.contains_key("resume-stale-predicate"),
        ));
        assert!(resume_handle_conflicts(&handle, true, true));
        handle.terminal_attached = true;
        assert!(resume_handle_conflicts(&handle, true, false));
        handle.terminal_attached = false;
        assert!(!resume_handle_conflicts(&handle, true, false));
        handle.resume_in_progress = true;
        assert!(resume_handle_conflicts(&handle, true, false));
    }

    fn harness_session_report(id: &str, confidence: f64) -> metadata::HarnessSessionReport {
        metadata::HarnessSessionReport {
            harness_session_id: format!("native-{id}"),
            source: "test".into(),
            confidence,
        }
    }

    #[test]
    fn harness_session_report_application_accepts_and_persists_report() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "harness-report-accepted";
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&crate::test_support::test_session_metadata(
                id,
                "Harness report",
                root.path().display().to_string(),
                "running",
                "before",
                "before",
            ));

        let result = SessionApplication::new(state.clone())
            .report_harness_session(id, harness_session_report(id, 0.9))
            .unwrap();

        assert_eq!(result, metadata::HarnessSessionMergeResult::Accepted);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("native-harness-report-accepted")
        );
    }

    #[test]
    fn harness_session_report_application_ignores_lower_confidence() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "harness-report-lower";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Harness report",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("native-existing".into()),
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        metadata.harness_session_id_confidence = Some(0.9);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let result = SessionApplication::new(state)
            .report_harness_session(id, harness_session_report(id, 0.2))
            .unwrap();

        assert_eq!(
            result,
            metadata::HarnessSessionMergeResult::IgnoredLowerConfidence
        );
    }

    #[test]
    fn codex_session_report_replaces_identity_only_for_authenticated_recorded_clear() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "codex-identity-clear";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex session",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.harness = "codex".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("native-parent".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        metadata.harness_session_id_source = Some("codex_hook".into());
        metadata.harness_session_id_confidence = Some(0.98);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        crate::codex_session_store::block_native_label_refresh(id, "native-parent");
        let app = SessionApplication::new(state.clone());
        let report = metadata::HarnessSessionReport {
            harness_session_id: "native-child".into(),
            source: "codex_hook".into(),
            confidence: 0.98,
        };

        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                report.clone(),
                Some("startup"),
                Some("SessionStart"),
                true,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::IgnoredIdentityChange
        );
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                report.clone(),
                Some("clear"),
                Some("SessionStart"),
                false,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::IgnoredIdentityChange
        );
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                report.clone(),
                Some("clear"),
                Some("UserPromptSubmit"),
                true,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::Invalid
        );
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                report,
                Some("clear"),
                Some("SessionStart"),
                true,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::Accepted
        );

        let stored_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume
            .and_then(|resume| resume.harness_session_id);
        assert_eq!(stored_id.as_deref(), Some("native-child"));
        crate::codex_session_store::clear_native_label_refresh_block(id);
    }

    #[test]
    fn codex_clear_reset_grant_requires_authenticated_recorded_root_clear() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "codex-process-bound-clear";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex session",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.harness = "codex".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("native-parent".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let app = SessionApplication::new(state.clone());
        let parent_start = metadata::HarnessSessionReport {
            harness_session_id: "native-parent".into(),
            source: "codex_hook".into(),
            confidence: 0.98,
        };
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                parent_start,
                Some("startup"),
                Some("SessionStart"),
                true,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::Accepted
        );
        // Grant before input delivery acknowledgement: Codex may emit this
        // one clear event while the PTY write is still resolving.
        assert!(app.prepare_codex_identity_reset(id));

        let child_clear = metadata::HarnessSessionReport {
            harness_session_id: "native-child".into(),
            source: "codex_hook".into(),
            confidence: 0.98,
        };
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                child_clear.clone(),
                Some("clear"),
                Some("SessionStart"),
                false,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::IgnoredIdentityChange
        );
        assert_eq!(
            app.report_harness_session_with_codex_context(
                id,
                child_clear,
                Some("clear"),
                Some("SessionStart"),
                true,
            )
            .unwrap(),
            metadata::HarnessSessionMergeResult::Accepted
        );
        assert!(app.reset_session_topic(id, None));

        let stored_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume
            .and_then(|resume| resume.harness_session_id);
        assert_eq!(stored_id.as_deref(), Some("native-child"));
        app.clear_forgotten_session_tracking(id);
    }

    #[test]
    fn harness_session_report_application_distinguishes_invalid_and_missing() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        assert_eq!(
            application
                .report_harness_session(
                    "missing",
                    metadata::HarnessSessionReport {
                        harness_session_id: "bad id".into(),
                        source: "test".into(),
                        confidence: 0.9,
                    },
                )
                .unwrap(),
            metadata::HarnessSessionMergeResult::Invalid
        );
        assert_eq!(
            application
                .report_harness_session("missing", harness_session_report("missing", 0.9))
                .unwrap(),
            metadata::HarnessSessionMergeResult::NotFound
        );
    }

    #[test]
    fn harness_session_report_application_conflicts_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;

        assert_eq!(
            SessionApplication::new(state)
                .report_harness_session("missing", harness_session_report("missing", 0.9)),
            Err(SessionError::Conflict)
        );
    }

    #[test]
    fn harness_session_report_application_updates_live_resume_projection() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "harness-report-live";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Harness report",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.created_at = metadata.created_at.clone();
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let result = SessionApplication::new(state.clone())
            .report_harness_session(id, harness_session_report(id, 0.9))
            .unwrap();

        assert_eq!(result, metadata::HarnessSessionMergeResult::Accepted);
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("native-harness-report-live")
        );

        let result = SessionApplication::new(state.clone())
            .report_harness_session(id, harness_session_report(id, 0.9))
            .unwrap();
        assert_eq!(
            result,
            metadata::HarnessSessionMergeResult::IgnoredUnchanged
        );
        let workspace = state.workspace.lock().unwrap();
        let persisted_resume = workspace
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume
            .unwrap();
        assert_ne!(persisted_resume.last_seen_at.as_deref(), Some("before"));
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .resume
                .as_ref()
                .and_then(|resume| resume.last_seen_at.as_deref()),
            persisted_resume.last_seen_at.as_deref()
        );
    }

    #[test]
    fn report_plan_path_application_preserves_selection_and_validates_session_state() {
        let root = tempfile::tempdir().unwrap();
        git2::Repository::init(root.path()).unwrap();
        let reported = "docs/superpowers/plans/hook-plan.md";
        let plan = root.path().join(reported);
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(&plan, "# Hook plan\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        assert_eq!(
            application.report_plan_path("missing", root.path().join("plan.md").to_str().unwrap()),
            Err(SessionError::NotFound)
        );

        let mut dead = crate::test_support::test_session_metadata(
            "dead-plan",
            "Dead plan",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        dead.lifecycle = "ended".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&dead);
        assert_eq!(
            application
                .report_plan_path("dead-plan", root.path().join("plan.md").to_str().unwrap()),
            Err(SessionError::Conflict)
        );

        let mut invalid = crate::test_support::test_session_metadata(
            "invalid-plan",
            "Invalid plan",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        invalid.lifecycle = "alive".into();
        invalid.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&invalid);
        assert_eq!(
            application.report_plan_path("invalid-plan", "../outside.md"),
            Err(SessionError::EmptyBadRequest)
        );

        let mut selected = crate::test_support::test_session_metadata(
            "selected-plan",
            "Selected plan",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        selected.lifecycle = "alive".into();
        selected.lifecycle_phase = "active".into();
        selected.plan_path = Some(metadata::PlanReference {
            worktree_root: Some(root.path().display().to_string()),
            relative_path: "user-plan.md".into(),
            source: metadata::PlanSource::UserSelected,
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&selected);
        application
            .report_plan_path("selected-plan", "../outside.md")
            .unwrap();
        application
            .report_plan_path("selected-plan", plan.to_str().unwrap())
            .unwrap();
        let workspace_guard = state.workspace.lock().unwrap();
        let workspace = workspace_guard.as_ref().unwrap();
        let identity = crate::branch_documents::identity(root.path()).unwrap();
        let documents = workspace.metadata.branch_documents.load(&identity).unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(
            Path::new(&documents[0].reference.relative_path),
            Path::new(reported)
        );
        assert_eq!(
            documents[0].reference.source,
            metadata::PlanSource::HookReported
        );
        assert!(!documents[0].pinned);
        assert!(workspace.metadata.read_events("selected-plan").is_empty());
        drop(workspace_guard);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session("selected-plan")
                .unwrap()
                .plan_path
                .unwrap()
                .relative_path,
            "user-plan.md"
        );

        *state.workspace.lock().unwrap() = None;
        assert_eq!(
            application.report_plan_path("missing", "plan.md"),
            Err(SessionError::Conflict)
        );
    }

    async fn isolated_session_plan_home(test: &str) -> Option<PathBuf> {
        let exact = format!("session_application::tests::{test}");
        crate::test_support::isolated_git_fixture::home(
            &exact,
            "orkworks-session-plan-",
            "session_application.rs",
        )
        .await
    }

    #[tokio::test]
    async fn printed_plan_fallback_persists_valid_path_and_preserves_existing_plan() {
        let Some(home) = isolated_session_plan_home(
            "printed_plan_fallback_persists_valid_path_and_preserves_existing_plan",
        )
        .await
        else {
            return;
        };
        let root = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(root.path()).unwrap();
        let plan = root.path().join("docs/superpowers/plans/fallback.md");
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(&plan, "# fallback\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let id = "printed-fallback";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Fallback",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.cwd = root.path().display().to_string();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert!(application.persist_printed_plan_fallback_with_home(
            id,
            "docs/superpowers/plans/fallback.md",
            Some(&home),
        ));
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        let reference = stored.plan_path.unwrap();
        assert_eq!(
            Path::new(&reference.relative_path),
            Path::new("docs/superpowers/plans/fallback.md")
        );
        assert_eq!(
            reference.worktree_root,
            Some(root.path().canonicalize().unwrap().display().to_string())
        );
        assert_eq!(reference.source, metadata::PlanSource::TerminalFallback);
        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            "docs/superpowers/plans/fallback.md",
            Some(&home),
        ));
    }

    #[tokio::test]
    async fn printed_plan_fallback_persists_shell_home_path_from_its_worktree() {
        let Some(home) = isolated_session_plan_home(
            "printed_plan_fallback_persists_shell_home_path_from_its_worktree",
        )
        .await
        else {
            return;
        };
        let root = home.join("workspace/repo");
        std::fs::create_dir_all(root.join("docs/superpowers/specs")).unwrap();
        git2::Repository::init(&root).unwrap();
        let plan = root.join("docs/superpowers/specs/fallback.md");
        std::fs::write(&plan, "# fallback\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&root);
        let application = SessionApplication::new(state.clone());
        let id = "printed-home-fallback";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Fallback",
            root.display().to_string(),
            "running",
            "now",
            "now",
        );
        session.cwd = root.display().to_string();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert!(application.persist_printed_plan_fallback_with_home(
            id,
            "~/workspace/repo/docs/superpowers/specs/fallback.md",
            Some(&home),
        ));
        let reference = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .plan_path
            .unwrap();
        assert_eq!(
            reference.worktree_root,
            Some(root.canonicalize().unwrap().display().to_string())
        );
        assert_eq!(
            Path::new(&reference.relative_path),
            Path::new("docs/superpowers/specs/fallback.md")
        );
        assert_eq!(reference.source, metadata::PlanSource::TerminalFallback);
    }

    #[tokio::test]
    async fn printed_plan_fallback_resolves_relative_path_from_session_cwd() {
        let Some(home) = isolated_session_plan_home(
            "printed_plan_fallback_resolves_relative_path_from_session_cwd",
        )
        .await
        else {
            return;
        };
        let base = tempfile::tempdir_in(&home).unwrap();
        let main = base.path().join("main");
        let linked = base.path().join("linked");
        std::fs::create_dir_all(&main).unwrap();
        let run_git = |cwd: &Path, args: &[&str]| {
            let mut git_args = vec![
                "-c",
                "user.email=orkworks-test@example.invalid",
                "-c",
                "user.name=OrkWorks Test",
                "-c",
                "commit.gpgsign=false",
            ];
            git_args.extend_from_slice(args);
            let status = std::process::Command::new("git")
                .args(git_args)
                .current_dir(cwd)
                .status()
                .unwrap();
            assert!(status.success(), "git command failed: {args:?}");
        };
        run_git(&main, &["init", "-q"]);
        run_git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        run_git(&main, &["branch", "feature"]);
        run_git(
            &main,
            &["worktree", "add", "-q", linked.to_str().unwrap(), "feature"],
        );
        let plan = linked.join("specs/fallback.md");
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(&plan, "# fallback\n").unwrap();

        let state = crate::test_support::test_app_state_with_workspace(&main);
        let application = SessionApplication::new(state.clone());
        let id = "printed-linked-fallback";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Fallback",
            linked.display().to_string(),
            "running",
            "now",
            "now",
        );
        session.cwd = linked.display().to_string();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert!(application.persist_printed_plan_fallback_with_home(id, "specs/fallback.md", None,));
        let reference = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .plan_path
            .unwrap();
        assert_eq!(
            reference.worktree_root,
            Some(linked.canonicalize().unwrap().display().to_string())
        );
        assert_eq!(
            Path::new(&reference.relative_path),
            Path::new("specs/fallback.md")
        );
    }

    #[tokio::test]
    async fn printed_plan_fallback_protects_explicit_clear_and_ignores_invalid_state() {
        let Some(home) = isolated_session_plan_home(
            "printed_plan_fallback_protects_explicit_clear_and_ignores_invalid_state",
        )
        .await
        else {
            return;
        };
        let root = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(root.path()).unwrap();
        let plan = root.path().join("specs/fallback.md");
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(&plan, "# fallback\n").unwrap();
        let outside = tempfile::tempdir_in(&home).unwrap();
        let outside_plan = outside.path().join("outside.md");
        std::fs::write(&outside_plan, "# outside\n").unwrap();
        std::fs::write(home.join("outside-shell.md"), "# outside\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let id = "printed-clear";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Fallback",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            "specs/missing.md",
            Some(&home),
        ));
        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            outside_plan.to_str().unwrap(),
            Some(&home),
        ));
        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            "~/outside-shell.md",
            Some(&home),
        ));
        let result = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .merge_agent_attention_signal_with_plan(
                id,
                "waiting_for_input",
                None,
                &metadata::PlanPathUpdate::Clear,
                "now",
                "agent",
                1.0,
                false,
            );
        assert_eq!(result, metadata::AttentionMergeResult::Accepted);
        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            "specs/fallback.md",
            Some(&home),
        ));

        *state.workspace.lock().unwrap() = None;
        assert!(!application.persist_printed_plan_fallback_with_home(
            id,
            "specs/fallback.md",
            Some(&home),
        ));
    }

    #[test]
    fn append_terminal_output_batch_persists_records_in_order() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let id = "terminal-output-application";
        let records = vec![
            crate::metadata::TerminalOutputRecord::raw("first", "\r\n"),
            crate::metadata::TerminalOutputRecord::raw("second", "\n"),
        ];

        application.append_terminal_output_batch(id, &records);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_terminal_output(id, 10);
        assert_eq!(stored, records);
    }

    #[test]
    fn append_terminal_output_batch_releases_workspace_lock_before_disk_io() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let workspace_free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let workspace_free_hook = workspace_free.clone();
        let probe_state = state.clone();
        {
            let workspace = state.workspace.lock().unwrap();
            *workspace
                .as_ref()
                .unwrap()
                .metadata
                .before_terminal_output_write
                .lock()
                .unwrap() = Some(Box::new(move |_| {
                if probe_state.workspace.try_lock().is_ok() {
                    workspace_free_hook.store(true, std::sync::atomic::Ordering::Release);
                }
            }));
        }

        let application = SessionApplication::new(state.clone());
        let records = vec![crate::metadata::TerminalOutputRecord::raw("line-1", "\n")];
        application.append_terminal_output_batch("lock-free-output", &records);

        assert!(
            workspace_free.load(std::sync::atomic::Ordering::Acquire),
            "append_terminal_output_batch must not hold AppState.workspace lock during disk I/O"
        );
        let stored = application.get_terminal_output("lock-free-output");
        assert_eq!(stored.lines, records);
    }

    #[test]
    fn append_terminal_output_batch_is_a_noop_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;

        SessionApplication::new(state).append_terminal_output_batch(
            "terminal-output-missing-workspace",
            &[crate::metadata::TerminalOutputRecord::raw("ignored", "\n")],
        );

        assert!(!root
            .path()
            .join(".orkworks/events/terminal-output-missing-workspace.terminal")
            .exists());
    }

    #[test]
    fn terminal_metadata_queries_return_output_size_and_empty_missing_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "terminal-query-application";
        let records = vec![crate::metadata::TerminalOutputRecord::raw("line", "\r\n")];
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            workspace
                .metadata
                .append_terminal_output_records(id, &records);
            workspace.metadata.write_terminal_size(id, 120, 40);
        }

        let application = SessionApplication::new(state.clone());
        let query = application.get_terminal_output(id);
        assert_eq!(query.lines, records);
        assert_eq!(query.size, Some((120, 40)));

        *state.workspace.lock().unwrap() = None;
        let query = application.get_terminal_output(id);
        assert!(query.lines.is_empty());
        assert_eq!(query.size, None);
    }

    #[test]
    fn summary_log_query_filters_incomplete_events_and_orphan_sessions() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "summary-query-application";
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            workspace
                .metadata
                .write_session(&crate::test_support::test_session_metadata(
                    id,
                    "Summary query",
                    root.path().display().to_string(),
                    "ended",
                    "t0",
                    "t0",
                ));
            for event in [
                metadata::Event {
                    event_type: "status".into(),
                    timestamp: "t0".into(),
                    status: "ended".into(),
                    observed_status: None,
                    confidence: None,
                    summary: None,
                    source: None,
                    recommendation_id: None,
                },
                metadata::Event {
                    event_type: "checkpoint".into(),
                    timestamp: "t1".into(),
                    status: "working".into(),
                    observed_status: Some("working".into()),
                    confidence: Some(0.9),
                    summary: Some("Checkpoint".into()),
                    source: Some("peon".into()),
                    recommendation_id: None,
                },
                metadata::Event {
                    event_type: "checkpoint".into(),
                    timestamp: "t2".into(),
                    status: "working".into(),
                    observed_status: Some("working".into()),
                    confidence: None,
                    summary: Some("No source".into()),
                    source: None,
                    recommendation_id: None,
                },
            ] {
                workspace.metadata.append_event(id, &event);
            }
        }

        let application = SessionApplication::new(state.clone());
        let entries = application.get_summary_log(id).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].timestamp, "t1");
        assert_eq!(entries[0].summary, "Checkpoint");
        assert_eq!(entries[0].source, "peon");
        assert_eq!(entries[0].confidence, Some(0.9));
        assert!(application.get_summary_log("orphan").unwrap().is_empty());

        *state.workspace.lock().unwrap() = None;
        assert!(application.get_summary_log(id).unwrap().is_empty());
    }

    #[test]
    fn trim_terminal_output_keeps_recent_records_in_active_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "terminal-output-trim-application";
        let output_path = root
            .path()
            .join(".orkworks-test/events/terminal-output-trim-application.terminal");
        std::fs::create_dir_all(output_path.parent().unwrap()).unwrap();
        let content = (0..=crate::metadata::TERMINAL_OUTPUT_MAX_LINES)
            .map(|index| format!("line {index}\n"))
            .collect::<String>();
        std::fs::write(&output_path, content).unwrap();

        SessionApplication::new(state.clone()).trim_terminal_output(id);

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_terminal_output(id, crate::metadata::TERMINAL_OUTPUT_MAX_LINES + 1);
        assert_eq!(stored.len(), crate::metadata::TERMINAL_OUTPUT_MAX_LINES);
        assert_eq!(stored.first().unwrap().text(), "line 1");
        assert_eq!(stored.last().unwrap().text(), "line 1000");
    }

    #[test]
    fn trim_terminal_output_is_a_noop_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;

        SessionApplication::new(state).trim_terminal_output("terminal-output-trim-missing");

        assert!(!root
            .path()
            .join(".orkworks-test/events/terminal-output-trim-missing.terminal")
            .exists());
    }

    #[test]
    fn persist_process_transition_updates_metadata_and_clears_prompt_fields() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "process-transition-application";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Process transition",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.connectivity = "online".into();
        session.terminal_outcome = None;
        session.needs_user_input = Some(true);
        session.detected_question = Some("continue?".into());
        session.suggested_options = Some(vec!["yes".into()]);
        session.metadata_source = "process".into();
        session.metadata_confidence = 0.7;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert!(
            SessionApplication::new(state.clone()).persist_process_transition(
                id,
                None,
                crate::runtime::observed_status::ProcessTransition::CommittedWorking,
            )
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
        assert_eq!(stored.observed_status.as_deref(), Some("working"));
        assert_eq!(stored.attention.as_deref(), Some("working"));
        assert_eq!(stored.metadata_source, "process");
        assert_eq!(stored.attention_confidence(), 1.0);
        assert!(stored.needs_user_input.is_none());
        assert!(stored.detected_question.is_none());
        assert!(stored.suggested_options.is_none());
    }

    #[test]
    fn persist_process_transition_is_a_safe_noop_without_workspace_or_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let transition = crate::runtime::observed_status::ProcessTransition::CommittedWorking;

        assert!(!application.persist_process_transition("missing", None, transition));
        *state.workspace.lock().unwrap() = None;
        assert!(!application.persist_process_transition("missing", None, transition));
    }

    #[test]
    fn persist_process_transition_live_only_requires_matching_generation() {
        use crate::runtime::observed_status::ProcessTransition;

        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "live-only-process-transition";
        let mut handle = attention_test_handle(id, root.path());
        handle.info.lifecycle = "alive".into();
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        *state.workspace.lock().unwrap() = None;
        let app = SessionApplication::new(state.clone());

        assert!(!app.persist_process_transition(id, None, ProcessTransition::CommittedWorking));
        assert!(!app.persist_process_transition(
            id,
            Some(generation.wrapping_add(1)),
            ProcessTransition::CommittedWorking
        ));
        assert!(app.persist_process_transition(
            id,
            Some(generation),
            ProcessTransition::CommittedWorking
        ));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention.as_deref(),
            Some("working")
        );
    }

    #[test]
    fn persist_process_transition_idle_only_clears_warning_for_newer_activity() {
        use crate::runtime::observed_status::ProcessTransition;

        let current = "2026-12-05T00:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        for (activity, warning_cleared) in [
            ("invalid", false),
            ("2026-12-04T00:00:00Z", false),
            ("2026-12-05T00:00:00Z", false),
            ("2026-12-06T00:00:00Z", true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = "process-transition-activity";
            let mut meta = crate::test_support::test_session_metadata(
                id,
                "Topic",
                root.path().display().to_string(),
                "running",
                "now",
                activity,
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            meta.terminal_outcome = None;
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
            let mut handle = attention_test_handle(id, root.path());
            handle.runtime.last_interactive_at = current;
            handle.runtime.set_auto_archive_warning(current, current);
            state.sessions.lock().unwrap().insert(id.into(), handle);

            assert!(
                SessionApplication::new(state.clone()).persist_process_transition(
                    id,
                    None,
                    ProcessTransition::IdleTimeout
                )
            );
            let sessions = state.sessions.lock().unwrap();
            let runtime = &sessions[id].runtime;
            assert_eq!(
                runtime.auto_archive_warned_at.is_none(),
                warning_cleared,
                "{activity}"
            );
            assert_eq!(
                runtime.auto_archive_scheduled_at.is_none(),
                warning_cleared,
                "{activity}"
            );
            let expected = if warning_cleared {
                activity.parse().unwrap()
            } else {
                current
            };
            assert_eq!(runtime.last_interactive_at, expected, "{activity}");
        }
    }

    #[test]
    fn read_plan_content_application_returns_persisted_markdown() {
        let root = tempfile::tempdir().unwrap();
        let plan_dir = root.path().join("docs/superpowers/plans");
        std::fs::create_dir_all(&plan_dir).unwrap();
        std::fs::write(plan_dir.join("plan.md"), "# persisted plan\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let mut session = crate::test_support::test_session_metadata(
            "plan-content",
            "Plan content",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.plan_path = Some("docs/superpowers/plans/plan.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        assert_eq!(
            SessionApplication::new(state).read_plan_content("plan-content"),
            Ok("# persisted plan\n".into())
        );
    }

    #[test]
    fn read_plan_content_application_maps_lookup_and_file_failures_to_conflict_or_not_found() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        assert_eq!(
            application.read_plan_content("missing"),
            Err(SessionError::NotFound)
        );

        let mut no_plan = crate::test_support::test_session_metadata(
            "no-plan",
            "No plan",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        no_plan.plan_path = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&no_plan);
        assert_eq!(
            application.read_plan_content("no-plan"),
            Err(SessionError::Conflict)
        );

        let mut invalid = crate::test_support::test_session_metadata(
            "invalid-plan",
            "Invalid plan",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        invalid.plan_path = Some("../outside.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&invalid);
        assert_eq!(
            application.read_plan_content("invalid-plan"),
            Err(SessionError::Conflict)
        );

        let mut unreadable = crate::test_support::test_session_metadata(
            "unreadable-plan",
            "Unreadable plan",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        unreadable.plan_path = Some("docs/superpowers/plans/missing.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&unreadable);
        assert_eq!(
            application.read_plan_content("unreadable-plan"),
            Err(SessionError::Conflict)
        );

        *state.workspace.lock().unwrap() = None;
        assert_eq!(
            application.read_plan_content("no-plan"),
            Err(SessionError::Conflict)
        );
    }

    #[test]
    fn report_plan_path_application_normalizes_and_appends_agent_event_without_attention_change() {
        let root = tempfile::tempdir().unwrap();
        let plan_dir = root.path().join("docs/superpowers/plans");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "hook-plan";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Hook plan",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.attention = Some("working".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        SessionApplication::new(state.clone())
            .report_plan_path(id, plan.to_str().unwrap())
            .unwrap();

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        let reference = stored.plan_path.unwrap();
        assert_eq!(
            Path::new(&reference.relative_path),
            Path::new("docs/superpowers/plans/plan.md")
        );
        assert_eq!(reference.source, metadata::PlanSource::HookReported);
        assert_eq!(stored.attention.as_deref(), Some("working"));
        let event = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .into_iter()
            .find(|event| event.event_type == "session.plan_path_hooked")
            .unwrap();
        assert_eq!(event.source.as_deref(), Some("agent"));
        assert_eq!(event.confidence, Some(1.0));
    }

    #[test]
    fn report_plan_path_application_does_not_append_event_when_session_write_fails() {
        let root = tempfile::tempdir().unwrap();
        let plan_dir = root.path().join("docs/superpowers/plans");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "write-fails-plan";
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Write fails",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let sessions_path = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_path.join(format!("{id}.json.write-blocked"))).unwrap();

        assert_eq!(
            SessionApplication::new(state.clone()).report_plan_path(id, plan.to_str().unwrap()),
            Err(SessionError::Internal("application operation failed"))
        );
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .into_iter()
            .all(|event| event.event_type != "session.plan_path_hooked"));
    }

    #[tokio::test]
    async fn create_returns_pre_spawn_info_after_persisting_creating_session() {
        let root = tempfile::tempdir().unwrap();
        let mut state = crate::test_support::test_app_state_with_workspace(root.path());
        Arc::get_mut(&mut state).unwrap().peon.config.enabled = true;
        let application = SessionApplication::new(state.clone());

        let info = application
            .create_session(CreateSessionCommand {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            })
            .await
            .unwrap();

        assert_eq!(info.status, "creating");
        assert_eq!(info.next_prompt_enabled, Some(true));
        assert_eq!(
            info.organization.session_state,
            Some(crate::session_archive::SessionState::Active)
        );
        assert!(info.organization.session_action_token.is_some());
        assert_eq!(
            info.created_at,
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&info.id)
                .unwrap()
                .created_at,
        );
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&info.id)
            .is_some());
    }

    #[tokio::test]
    async fn create_without_a_workspace_does_not_start_an_untracked_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let application = SessionApplication::new(state.clone());

        assert!(matches!(
            application
                .create_session(CreateSessionCommand {
                    harness_id: Some("generic-shell".into()),
                    ..Default::default()
                })
                .await,
            Err(SessionError::Conflict)
        ));
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_aborts_if_workspace_closes_during_git_scan() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let request = git_creation_request(&state);
        let state_for_scan = state.clone();

        let result = create_session_workflow(state.clone(), request, move |cwd| {
            *state_for_scan.workspace.lock().unwrap() = None;
            git::detect(cwd)
        })
        .await;

        assert!(matches!(result, Err(SessionError::Conflict)));
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_aborts_if_workspace_is_replaced_at_same_path_during_git_scan() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let replacement = crate::test_support::test_app_state_with_workspace(root.path());
        let request = git_creation_request(&state);
        let state_for_scan = state.clone();
        let replacement_for_scan = replacement.clone();

        let result = create_session_workflow(state.clone(), request, move |cwd| {
            *state_for_scan.workspace.lock().unwrap() =
                replacement_for_scan.workspace.lock().unwrap().take();
            git::detect(cwd)
        })
        .await;

        assert!(matches!(result, Err(SessionError::Conflict)));
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn resume_without_a_workspace_returns_conflict() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let application = SessionApplication::new(state);

        assert!(matches!(
            application.resume_session("missing", None, None).await,
            Err(SessionError::Conflict)
        ));
    }

    #[tokio::test]
    async fn codex_resume_refuses_an_id_without_a_saved_local_rollout() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "codex-resume-unsaved";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.cwd = root.path().display().to_string();
        metadata.harness = "codex".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("orkworks-test-thread-without-rollout".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        assert!(matches!(
            SessionApplication::new(state)
                .resume_session(id, None, None)
                .await,
            Err(SessionError::BadRequest(
                "Codex has no saved local session for this ID"
            ))
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn opencode_exact_resume_refuses_deleted_native_data_without_claiming_a_runtime() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let executable = root.path().join("opencode-fixture");
        let path = root.path().join("opencode-fixture.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE session_v2 (id TEXT PRIMARY KEY)")
            .unwrap();
        std::fs::write(
            &executable,
            r#"#!/bin/sh
if [ "$1" = debug ]; then printf '%s\n' "$0.db"; else touch "$0.started"; fi
"#,
        )
        .unwrap();
        crate::test_support::make_test_executable(&executable);
        #[cfg(target_os = "macos")]
        {
            // First execution of a new script inode can exceed the 3-second
            // production probe deadline under load. Prepare this synthetic
            // fixture via its read-only debug path before exercising resume.
            let mut preparation = std::process::Command::new(&executable);
            preparation
                .env_clear()
                .args(["debug", "paths", "db"])
                .current_dir(root.path());
            let output = crate::probe_process::run(
                &mut preparation,
                crate::probe_process::ProbePolicy {
                    max_bytes: 8192,
                    reject_overflow: true,
                    require_success: true,
                },
                std::time::Duration::from_secs(30),
            )
            .await
            .expect("synthetic OpenCode fixture preparation timed out or failed");
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                path.display().to_string()
            );
            assert!(output.stderr.is_empty());
            assert!(!root.path().join("opencode-fixture.started").exists());
        }
        state
            .harness_store
            .mutate(&state.harness_catalog, |doc| {
                doc.overrides.entry("opencode".into()).or_default().resume =
                    Some(Some(harness::definition::ResumePatch {
                        exact: Some(Some(harness::CommandTemplate {
                            command: executable.display().to_string(),
                            args: vec![
                                "--standalone".into(),
                                "--session".into(),
                                "{harnessSessionId}".into(),
                            ],
                        })),
                        ..Default::default()
                    }));
                Ok(())
            })
            .unwrap();
        let id = "opencode-missing-native";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("ses_deleted".into()),
            latest_fallback: true,
            last_seen_at: None,
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let result = SessionApplication::new(state.clone())
            .resume_session(id, Some(harness::ResumeStrategy::Exact), None)
            .await;
        match &result {
            Err(SessionError::BadRequest(
                "OpenCode has no saved local conversation for this exact ID; no replacement was started.",
            )) => {}
            Err(other) => {
                panic!("expected missing-conversation BadRequest, got Err({other:?})")
            }
            Ok(info) => panic!(
                "expected missing-conversation BadRequest, got Ok(id={}, status={}, lifecycle_phase={})",
                info.id, info.status, info.lifecycle_phase
            ),
        }
        assert!(!state.sessions.lock().unwrap().contains_key(id));
        assert!(!root.path().join("opencode-fixture.started").exists());
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.resume, meta.resume);
        assert_eq!(saved.lifecycle_phase, "ended");
    }

    #[tokio::test]
    async fn codex_resume_refuses_missing_id_even_when_custom_latest_fallback_exists() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("codex".into()).or_default();
                override_patch.resume = Some(Some(harness::definition::ResumePatch {
                    latest_repo: Some(Some(harness::CommandTemplate {
                        command: "codex".into(),
                        args: vec!["resume".into(), "--last".into()],
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();

        let id = "codex-resume-no-id";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.cwd = root.path().display().to_string();
        metadata.harness = "codex".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestRepo,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        assert!(matches!(
            SessionApplication::new(state)
                .resume_session(id, None, None)
                .await,
            Err(SessionError::BadRequest(
                "Codex session has no captured native ID"
            ))
        ));
    }

    #[tokio::test]
    async fn resume_admission_conflict_is_returned_through_the_application_seam() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "resume-admission-conflict";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Resume conflict",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.cwd = root.path().display().to_string();
        metadata.harness = "opencode".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = crate::test_support::test_session_info(
            id,
            "Resume conflict",
            root.path().display().to_string(),
            "running",
            "before",
        );
        info.lifecycle_phase = "active".into();
        let handle = SessionHandle {
            info,
            active_work_hook: false,
            kill_tx,
            output_buffer: peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
            ),
            terminal_attached: false,
            resume_in_progress: true,
            capacity: crate::capacity_state::CapacityState::default(),
        };
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let result = SessionApplication::new(state)
            .resume_session(id, None, None)
            .await;

        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_SESSION_RUNNING
            ))
        ));
    }

    #[tokio::test]
    async fn resume_startup_failure_restores_claim_state_and_publishes_error_metadata() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("opencode".into()).or_default();
                override_patch.resume = Some(Some(harness::definition::ResumePatch {
                    latest_cwd: Some(Some(harness::CommandTemplate {
                        command: "orkworks-resume-command-that-does-not-exist".into(),
                        args: vec![],
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();
        let id = "resume-startup-failure";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Resume startup failure",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.cwd = root.path().display().to_string();
        metadata.harness = "opencode".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        let ws = state.workspace.lock().unwrap();
        ws.as_ref().unwrap().metadata.write_session(&metadata);
        ws.as_ref()
            .unwrap()
            .metadata
            .write_terminal_size(id, 120, 40);
        drop(ws);

        let result = SessionApplication::new(state.clone())
            .resume_session(id, None, None)
            .await;

        let error = result.unwrap_err();
        assert!(matches!(error, SessionError::StartupFailed(_)));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(id)
                    .is_some_and(|handle| !handle.resume_in_progress)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("startup-failure finalization clears the runtime claim");
        let handle = state.sessions.lock().unwrap().get(id).unwrap().info.clone();
        assert_eq!(handle.status, "error");
        assert_eq!(handle.lifecycle_phase, "ended");
        let ws = state.workspace.lock().unwrap();
        let stored = ws.as_ref().unwrap().metadata.read_session(id).unwrap();
        assert_eq!(stored.status, "error");
        assert_eq!(stored.lifecycle_phase, "ended");
        let raw = serde_json::to_value(&stored).unwrap();
        assert_eq!(raw["startupFailure"]["code"], "process_spawn_failed");
        assert_eq!(raw["startupFailure"]["operation"], "resume");
        assert_eq!(
            serde_json::to_value(&handle).unwrap()["startupFailure"],
            raw["startupFailure"]
        );
        assert_ne!(
            ws.as_ref().unwrap().metadata.read_terminal_size(id),
            Some((120, 40))
        );
    }

    #[tokio::test]
    async fn report_attention_application_seam_persists_an_accepted_signal() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-application";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        SessionApplication::new(state.clone())
            .report_attention(
                id,
                AttentionSignal {
                    status: "waiting_for_input".into(),
                    message: Some("question".into()),
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    observed_at: None,
                    cwd: None,
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                    report_token: None,
                },
            )
            .await
            .unwrap();

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(stored.attention.as_deref(), Some("needs_you"));
    }

    #[tokio::test]
    async fn report_attention_application_seam_rejects_invalid_status() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let result = SessionApplication::new(state)
            .report_attention(
                "missing",
                AttentionSignal {
                    status: "invalid".into(),
                    message: None,
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    observed_at: None,
                    cwd: None,
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                    report_token: None,
                },
            )
            .await;
        assert!(matches!(result, Err(SessionError::EmptyBadRequest)));
    }

    #[test]
    fn generic_attention_rechecks_prompt_authority_under_transition_fence() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "generic-attention-prompt-race";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Prompt race",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = "claude-code".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.metadata_source = "claude_hook".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        handle.info.metadata_source = Some("claude_hook".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", "generation", Some("native"));

        let transition_guard = state.prompt_transition_lock.lock().unwrap();
        let thread_state = state.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let report = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            SessionApplication::new(thread_state).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "working".into(),
                message: Some("stale generic report".into()),
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-10-03T05:00:00Z".into(),
                source: "agent".into(),
                confidence: 1.0,
                observed_at: None,
                hook_receipt_sequence: None,
                reject_stale_observed_at: false,
                update_hook_timestamp: false,
                clear_pending_work_signal: false,
                require_alive: false,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: None,
            })
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(
            !report.is_finished(),
            "generic attention merge must wait for the authority transition fence"
        );
        assert!(authority.activate(id, "claude-code", "generation", "native"));
        drop(transition_guard);

        assert!(matches!(
            report.join().unwrap(),
            Err(SessionError::EmptyBadRequest)
        ));
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        authority.remove(id);
    }

    fn terminal_status_fixture(id: &str) -> (tempfile::TempDir, Arc<AppState>, u64) {
        let (root, state, generation, _commands) = terminal_status_live_fixture(id);
        (root, state, generation)
    }

    fn terminal_status_live_fixture(
        id: &str,
    ) -> (
        tempfile::TempDir,
        Arc<AppState>,
        u64,
        tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    ) {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Status",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.harness = "codex".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("codex".into());
        handle.info.harness_id = Some("codex".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        let (runtime, commands) = crate::runtime::session_runtime::SessionRuntime::live(
            crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
            crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
        );
        handle.runtime = runtime;
        handle.runtime.terminal_status_profile =
            Some(crate::runtime::terminal_status::Profile::Codex);
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        (root, state, generation, commands)
    }

    fn antigravity_terminal_fixture(id: &str) -> (tempfile::TempDir, Arc<AppState>, u64) {
        let (root, state, generation) = terminal_status_fixture(id);
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .mutate_session_optional(id, WriteScope::NONE, |meta| {
                    meta.harness = "antigravity".into();
                    Ok(true)
                })
                .unwrap();
        }
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.info.harness = Some("antigravity".into());
            handle.info.harness_id = Some("antigravity".into());
            handle.runtime.terminal_status_profile =
                Some(crate::runtime::terminal_status::Profile::Antigravity);
        }
        (root, state, generation)
    }

    #[cfg(unix)]
    async fn resume_with_previous_attention(
        id: &str,
        harness_id: &str,
        source: &str,
        origin: &str,
    ) -> (tempfile::TempDir, Arc<AppState>, SessionApplication) {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let overrides = document.overrides.entry(harness_id.into()).or_default();
                overrides.resume = Some(Some(harness::definition::ResumePatch {
                    exact: Some(Some(harness::CommandTemplate {
                        command: "/bin/sh".into(),
                        args: vec!["-c".into(), "read -r line".into()],
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Resume fixture",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = harness_id.into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("fixture-conversation".into()),
            latest_fallback: false,
            last_seen_at: None,
        });
        meta.provenance.attention_source = Some(source.into());
        meta.provenance.attention_origin = Some(origin.into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let app = SessionApplication::new(state.clone());
        app.resume_session(id, Some(harness::ResumeStrategy::Exact), None)
            .await
            .unwrap();
        (root, state, app)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_exact_resume_accepts_committed_input_after_previous_peon_attention() {
        use crate::runtime::observed_status::{mark_committed_input_working, CommittedInput};

        let id = "claude-resume-peon-attention";
        let (_root, state, app) =
            resume_with_previous_attention(id, "claude-code", "peon", "peon").await;
        let before = stored_observed_status(&state, id);
        mark_committed_input_working(
            &state,
            id,
            CommittedInput {
                output_boundary: None,
                line_completed: true,
                printable_keystroke: false,
                mouse_button_event: false,
            },
        );
        let observed = stored_observed_status(&state, id);
        let live = state.sessions.lock().unwrap()[id].info.attention.clone();
        app.delete_session(id).await.unwrap();

        assert_eq!(before, None);
        assert_eq!(observed.as_deref(), Some("working"));
        assert_eq!(live.as_deref(), Some("working"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_exact_resume_accepts_working_after_previous_agent_attention() {
        use crate::runtime::terminal_status::{Profile, Status};

        let id = "antigravity-resume-agent-attention";
        let (_root, state, app) =
            resume_with_previous_attention(id, "antigravity", "agent", "direct_agent").await;
        let generation = {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            // The fixture shell bypasses executable qualification. Exercise the
            // same status application used by a qualified Antigravity runtime.
            handle.runtime.terminal_status_profile = Some(Profile::Antigravity);
            handle.runtime.run_generation()
        };
        let accepted = app.apply_terminal_status(id, generation, Status::Working);
        let observed = stored_observed_status(&state, id);
        app.delete_session(id).await.unwrap();

        assert!(accepted);
        assert_eq!(observed.as_deref(), Some("working"));
    }

    #[test]
    fn build_resumed_session_runtime_sets_terminal_status_request_for_antigravity_continue_resume()
    {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let registry = state.harness_catalog.read().unwrap().clone();
        let harness = registry.get("antigravity").unwrap();
        let command = harness
            .build_resume(
                harness::ResumeStrategy::LatestCwd,
                &root.path().display().to_string(),
                None,
                None,
                None,
            )
            .unwrap();
        let mut meta = crate::test_support::test_session_metadata(
            "antigravity-continue-resume",
            "Antigravity continue",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "antigravity".into();
        let prepared = PreparedResumeLaunch {
            meta,
            command: command.clone(),
            strategy: harness::ResumeStrategy::LatestCwd,
            capacity_check_pending: false,
            active_work_hook: false,
            resume_root: root.path().to_path_buf(),
            managed_worktree_root: None,
        };

        let (runtime, _control_rx) =
            build_resumed_session_runtime(&registry, &prepared, None, None);
        assert!(
            runtime.terminal_status_request.is_some(),
            "built-in Antigravity --continue resume must qualify for native terminal status"
        );
        assert!(
            runtime.worktree_instruction_request.is_none(),
            "--continue resume without exact native_id must keep worktree_instruction_request None"
        );

        let mut rejected = prepared;
        rejected.strategy = harness::ResumeStrategy::LatestRepo;
        let (latest_repo_runtime, _control_rx) =
            build_resumed_session_runtime(&registry, &rejected, None, None);
        assert!(
            latest_repo_runtime.terminal_status_request.is_none(),
            "LatestRepo resume must not qualify for native terminal status"
        );

        rejected.strategy = harness::ResumeStrategy::None;
        let (none_strategy_runtime, _control_rx) =
            build_resumed_session_runtime(&registry, &rejected, None, None);
        assert!(
            none_strategy_runtime.terminal_status_request.is_none(),
            "None resume strategy must not qualify for native terminal status"
        );

        rejected.strategy = harness::ResumeStrategy::LatestCwd;
        let stale_native_id = "12345678-1234-1234-1234-123456789abc".to_string();
        let (stale_id_runtime, _control_rx) =
            build_resumed_session_runtime(&registry, &rejected, Some(&stale_native_id), None);
        assert!(
            stale_id_runtime.terminal_status_request.is_none(),
            "LatestCwd resume with a stale native_id must be rejected"
        );
        assert!(
            stale_id_runtime.worktree_instruction_request.is_none(),
            "LatestCwd resume must never enable worktree_instruction_request"
        );

        rejected.command.args.push("--unqualified-flag".into());
        let (modified_runtime, _control_rx) =
            build_resumed_session_runtime(&registry, &rejected, None, None);
        assert!(
            modified_runtime.terminal_status_request.is_none(),
            "modified --continue argv must be rejected"
        );
    }

    #[test]
    fn build_session_runtime_captures_claude_command_digest_on_create_and_resume() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let registry = state.harness_catalog.read().unwrap().clone();
        let claude = registry.get("claude-code").unwrap();
        let cwd = root.path().display().to_string();

        // Fresh built-in `claude` launch captures sha256("claude").
        let launch_command = claude.build_launch(&cwd, None);
        let resolved_launch = ResolvedSessionLaunch {
            session_harness_id: Some("claude-code".into()),
            active_work_hook: true,
            model: None,
            command: launch_command.clone(),
            provider_id: None,
            provider_label: None,
        };
        let (created_runtime, _rx) = build_created_session_runtime(
            None,
            Some("claude-code"),
            Some(claude),
            &resolved_launch,
            None,
            None,
            true,
        );
        let expected_default = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"claude"));
        assert_eq!(
            created_runtime.claude_command_digest.as_deref(),
            Some(expected_default.as_str())
        );

        // Overridden absolute executable path captures sha256(override_path).
        let custom_path = root.path().join("bin").join("claude");
        let custom_path_str = custom_path.to_string_lossy().to_string();
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                document.overrides.insert(
                    "claude-code".into(),
                    serde_json::from_value(serde_json::json!({
                        "launch": { "command": custom_path_str }
                    }))
                    .unwrap(),
                );
                Ok(())
            })
            .unwrap();
        let overridden_registry = state.harness_catalog.read().unwrap().clone();
        let overridden_claude = overridden_registry.get("claude-code").unwrap();
        let overridden_resolved = ResolvedSessionLaunch {
            session_harness_id: Some("claude-code".into()),
            active_work_hook: true,
            model: None,
            command: overridden_claude.build_launch(&cwd, None),
            provider_id: None,
            provider_label: None,
        };
        let (overridden_runtime, _rx) = build_created_session_runtime(
            None,
            Some("claude-code"),
            Some(overridden_claude),
            &overridden_resolved,
            None,
            None,
            true,
        );
        let expected_override = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
            custom_path_str.as_bytes(),
        ));
        assert_eq!(
            overridden_runtime.claude_command_digest.as_deref(),
            Some(expected_override.as_str())
        );

        // Relative command override leaves claude_command_digest as None.
        let mut relative_resolved = overridden_resolved;
        relative_resolved.command.program = "bin/claude".into();
        let (relative_runtime, _rx) = build_created_session_runtime(
            None,
            Some("claude-code"),
            Some(overridden_claude),
            &relative_resolved,
            None,
            None,
            true,
        );
        assert_eq!(relative_runtime.claude_command_digest, None);

        // Non-Claude harness (codex) leaves claude_command_digest as None.
        let codex = registry.get("codex").unwrap();
        let codex_resolved = ResolvedSessionLaunch {
            session_harness_id: Some("codex".into()),
            active_work_hook: false,
            model: None,
            command: codex.build_launch(&cwd, None),
            provider_id: None,
            provider_label: None,
        };
        let (codex_runtime, _rx) = build_created_session_runtime(
            None,
            Some("codex"),
            Some(codex),
            &codex_resolved,
            None,
            None,
            false,
        );
        assert_eq!(codex_runtime.claude_command_digest, None);

        // Resumed built-in Claude session captures sha256(prepared.command.program).
        let resume_command = claude
            .build_resume(
                harness::ResumeStrategy::Exact,
                &cwd,
                Some("12345678-1234-1234-1234-123456789abc"),
                None,
                None,
            )
            .unwrap();
        let expected_resume = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
            resume_command.program.as_bytes(),
        ));
        let mut meta = crate::test_support::test_session_metadata(
            "claude-resume-digest",
            "Claude resume",
            cwd,
            "ended",
            "before",
            "before",
        );
        meta.harness = "claude-code".into();
        let prepared = PreparedResumeLaunch {
            meta,
            command: resume_command,
            strategy: harness::ResumeStrategy::Exact,
            capacity_check_pending: false,
            active_work_hook: true,
            resume_root: root.path().to_path_buf(),
            managed_worktree_root: None,
        };
        let (resumed_runtime, _rx) = build_resumed_session_runtime(
            &registry,
            &prepared,
            Some(&"12345678-1234-1234-1234-123456789abc".to_string()),
            None,
        );
        assert_eq!(
            resumed_runtime.claude_command_digest.as_deref(),
            Some(expected_resume.as_str())
        );
    }

    #[tokio::test]
    async fn antigravity_terminal_work_rechecks_only_a_local_cap() {
        use crate::runtime::terminal_status::Status;
        let id = "agy-recheck";
        let (_root, state, generation) = antigravity_terminal_fixture(id);
        let app = SessionApplication::new(state.clone());
        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let patterns = [quota.to_lowercase()];
        let mut rows = Vec::new();
        let mut capped_after = |row: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let cap = &mut sessions.get_mut(id).unwrap().capacity;
            rows.push(row.to_owned());
            cap.record_output(1, row.len() as u64);
            let observation = cap.observe(&patterns, &rows, "");
            cap.apply_observation(&observation);
            observation.at_usage_limit
        };
        assert!(capped_after(quota));
        assert!(!app.apply_terminal_status(id, generation + 1, Status::Working));
        assert!(app.apply_terminal_status(id, generation, Status::Idle));
        assert!(capped_after("idle redraw"));
        assert!(app.apply_terminal_status(id, generation, Status::Working));
        assert!(capped_after(quota));
        assert!(capped_after("redraw"));
        assert!(app.apply_terminal_status(id, generation, Status::Working));
        assert!(!capped_after("Running command"));
        assert!(capped_after(quota));

        // A long turn may stay Working across multiple model invocations.
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "antigravity-test-token".into(),
        );
        let invocation = || antigravity_attention_signal("PreInvocation", "working");
        let at = invocation()
            .observed_at
            .unwrap()
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .runtime
            .usage_limit_latched_at = Some(at);
        app.report_attention(id, invocation()).await.unwrap();
        assert!(capped_after("redraw after stale hook"));
        let fresh = |time: &str| {
            let mut signal = invocation();
            signal.observed_at = Some(time.into());
            signal
        };
        app.report_attention(id, fresh("2026-11-20T12:00:01.123456Z"))
            .await
            .unwrap();
        assert!(capped_after(quota));
        assert!(capped_after("idle redraw"));
        app.report_attention(id, fresh("2026-11-20T12:00:02.123456Z"))
            .await
            .unwrap();
        assert!(
            state.sessions.lock().unwrap()[id]
                .capacity
                .at_usage_limit_latched
        );
        assert!(!capped_after("Running next command"));
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_origin(),
            Some("antigravity_terminal")
        );
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
    }

    #[tokio::test]
    async fn antigravity_pre_invocation_advances_recheck_past_repaint_and_handles_missing_latch_time(
    ) {
        let id = "agy-preinv-rearm";
        let (_root, state, _generation) = antigravity_terminal_fixture(id);
        let app = SessionApplication::new(state.clone());
        struct ClearToken<'a>(&'a str);
        impl Drop for ClearToken<'_> {
            fn drop(&mut self) {
                crate::runtime::terminal_runtime::clear_workflow_report_token(self.0);
            }
        }
        let _clear = ClearToken(id);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "antigravity-test-token".into(),
        );

        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let patterns = [quota.to_lowercase()];
        let mut rows = Vec::new();
        let push_row = |rows: &mut Vec<String>, row: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut(id).unwrap();
            rows.push(row.to_owned());
            h.output_buffer.push(row.into());
            h.capacity.record_output(1, row.len() as u64);
        };
        let observe_now = |rows: &[String]| {
            let mut sessions = state.sessions.lock().unwrap();
            let cap = &mut sessions.get_mut(id).unwrap().capacity;
            let obs = cap.observe(&patterns, rows, "");
            cap.apply_observation(&obs);
            obs.at_usage_limit
        };

        // Case 1: latched without a recorded usage_limit_latched_at still lets an
        // authenticated PreInvocation arm a recheck.
        push_row(&mut rows, quota);
        assert!(observe_now(&rows));
        assert!(state.sessions.lock().unwrap()[id]
            .runtime
            .usage_limit_latched_at
            .is_none());
        let mut first_hook = antigravity_attention_signal("PreInvocation", "working");
        first_hook.observed_at = Some("2026-11-20T12:00:01.000000Z".into());
        app.report_attention(id, first_hook).await.unwrap();
        push_row(&mut rows, "clean response without latch timestamp");
        assert!(!observe_now(&rows));

        // Case 2: Enter armed an earlier origin, then a TUI repaint echoed quota before
        // PreInvocation arrived; post-latch PreInvocation advances the recheck past the repaint.
        push_row(&mut rows, quota);
        assert!(observe_now(&rows));
        let latch_time = "2026-11-20T12:00:02.000000Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .runtime
            .usage_limit_latched_at = Some(latch_time);
        app.arm_usage_limit_recheck(id);
        push_row(&mut rows, quota);
        // Stale PreInvocation (observed <= latched) must not advance the origin.
        let mut stale_hook = antigravity_attention_signal("PreInvocation", "working");
        stale_hook.observed_at = Some("2026-11-20T12:00:02.000000Z".into());
        app.report_attention(id, stale_hook).await.unwrap();
        let origin_before = state.sessions.lock().unwrap()[id]
            .capacity
            .resume_scan_origin;
        // Fresh PreInvocation (observed > latched) advances the origin past the repaint.
        let mut fresh_hook = antigravity_attention_signal("PreInvocation", "working");
        fresh_hook.observed_at = Some("2026-11-20T12:00:03.000000Z".into());
        app.report_attention(id, fresh_hook).await.unwrap();
        assert_ne!(
            state.sessions.lock().unwrap()[id]
                .capacity
                .resume_scan_origin,
            origin_before
        );
        push_row(&mut rows, "clean model response after PreInvocation");
        assert!(!observe_now(&rows));
    }

    #[test]
    fn antigravity_terminal_status_persists_question_answer_and_completion() {
        use crate::runtime::terminal_status::{BlockedKind, Status};
        let id = "antigravity-native-attention";
        let (_root, state, generation) = antigravity_terminal_fixture(id);
        let app = SessionApplication::new(state.clone());
        for (status, expected, expected_reason) in [
            (Status::Working, "working", None),
            (
                Status::Blocked(BlockedKind::Question),
                "needs_you",
                Some(crate::session_types::AttentionReason::Question),
            ),
            (Status::Working, "working", None),
            (Status::Idle, "idle", None),
        ] {
            assert!(app.apply_terminal_status(id, generation, status));
            let workspace = state.workspace.lock().unwrap();
            let saved = workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(saved.attention.as_deref(), Some(expected));
            assert_eq!(saved.attention_source(), "backend_inference");
            assert_eq!(saved.attention_origin(), "antigravity_terminal");
            let live = &state.sessions.lock().unwrap()[id].info;
            assert_eq!(live.attention.as_deref(), Some(expected));
            assert_eq!(live.attention_reason, expected_reason);
        }
        assert!(!app.apply_terminal_status(
            id,
            generation + 1,
            Status::Blocked(BlockedKind::Permission)
        ));
    }

    #[tokio::test]
    async fn antigravity_native_activation_suppresses_only_authenticated_late_hooks() {
        use crate::runtime::terminal_status::{BlockedKind, Status};
        let id = "antigravity-late-hook";
        let (_root, state, generation) = antigravity_terminal_fixture(id);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "antigravity-test-token".into(),
        );
        let app = SessionApplication::new(state.clone());
        app.report_attention(id, antigravity_attention_signal("PreInvocation", "working"))
            .await
            .unwrap();
        assert_eq!(
            stored_observed_status(&state, id).as_deref(),
            Some("working")
        );
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
        assert!(app.apply_terminal_status(
            id,
            generation,
            Status::Blocked(BlockedKind::Permission)
        ));
        let mut late_stop = antigravity_attention_signal("Stop", "idle");
        late_stop.observed_at = Some("2026-11-20T12:00:01.123456Z".into());
        app.report_attention(id, late_stop).await.unwrap();
        assert_eq!(
            stored_observed_status(&state, id).as_deref(),
            Some("waiting_for_input")
        );
        let mut invalid = antigravity_attention_signal("Stop", "idle");
        invalid.report_token = Some("wrong-token".into());
        assert!(app.report_attention(id, invalid).await.is_err());
        assert!(app.apply_terminal_status(id, generation, Status::Unknown));
        let mut late_work = antigravity_attention_signal("PreInvocation", "working");
        late_work.observed_at = Some("2026-11-20T12:00:02.123456Z".into());
        app.report_attention(id, late_work).await.unwrap();
        assert!(state.sessions.lock().unwrap()[id].info.attention.is_none());
        assert!(stored_observed_status(&state, id).is_none());
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
    }

    #[test]
    fn antigravity_fresh_runtime_cannot_reuse_activation_or_old_generation() {
        use crate::runtime::terminal_status::{BlockedKind, Status};
        let id = "antigravity-replacement";
        let (_root, state, generation) = antigravity_terminal_fixture(id);
        let app = SessionApplication::new(state.clone());
        assert!(app.apply_terminal_status(id, generation, Status::Working));
        let fresh = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        let new_generation = fresh.run_generation();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = fresh;
        assert!(!app.apply_terminal_status(
            id,
            generation,
            Status::Blocked(BlockedKind::Permission)
        ));
        assert!(!app.apply_terminal_status(
            id,
            new_generation,
            Status::Blocked(BlockedKind::Permission)
        ));
        assert_eq!(
            stored_observed_status(&state, id).as_deref(),
            Some("working")
        );
    }

    #[test]
    fn antigravity_peon_idle_timeout_preserves_live_and_metadata_only_attention() {
        for live in [false, true] {
            let id = "antigravity-idle-timeout";
            let (_root, state, _) = antigravity_terminal_fixture(id);
            if !live {
                state.sessions.lock().unwrap().remove(id);
            }
            let snapshot = || {
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .try_read_revisioned_session(id)
                    .unwrap()
                    .unwrap()
            };
            let before = snapshot();
            SessionApplication::new(state.clone()).apply_idle_timeout(id, None);
            let after = snapshot();
            assert_eq!(after.revision, before.revision, "live={live}");
            assert_eq!(
                serde_json::to_value(after.metadata).unwrap(),
                serde_json::to_value(before.metadata).unwrap()
            );
            if live {
                assert!(state.sessions.lock().unwrap()[id].info.attention.is_none());
            }
        }
    }

    #[test]
    fn antigravity_peon_preserves_attention_before_native_activation() {
        for incoming in ["waiting_for_input", "working", "idle"] {
            let id = "antigravity-no-peon-prompt";
            let (_root, state, _) = antigravity_terminal_fixture(id);
            let app = SessionApplication::new(state.clone());
            let inference = crate::peon::PeonInference {
                observed_status: Some(incoming.into()),
                phase: None,
                summary: Some("Completed the fixture work".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Choose?".into()),
                suggested_options: Some(vec!["Alpha".into()]),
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
            assert!(
                app.persist_peon_observation_for_test(
                    id,
                    Some(&inference),
                    None,
                    Some("Completed the fixture work"),
                    &iso_now()
                )
                .inference_persisted
            );
            let workspace = state.workspace.lock().unwrap();
            let saved = workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(saved.observed_status, None, "{incoming}");
            assert_eq!(saved.attention, None, "{incoming}");
            assert_eq!(saved.needs_user_input, None);
            assert_eq!(saved.detected_question, None);
            assert_eq!(saved.suggested_options, None);
            assert_eq!(saved.summary.as_deref(), Some("Completed the fixture work"));
        }
    }

    #[test]
    fn codex_next_prompt_requires_a_committed_working_to_done_transition() {
        use crate::runtime::terminal_status::{BlockedKind, Status};
        let id = "codex-next-prompt";
        let (_root, state, generation, _commands) = terminal_status_live_fixture(id);
        let app = SessionApplication::new(state.clone());
        let ready = || {
            let mut sessions = state.sessions.lock().unwrap();
            crate::next_prompt::begin(sessions.get_mut(id).unwrap()).is_some()
        };
        for status in [
            Status::Idle,
            Status::CodexDone,
            Status::Working,
            Status::Blocked(BlockedKind::Permission),
            Status::CodexDone,
            Status::Working,
            Status::Failed,
            Status::Working,
            Status::Idle,
            Status::Working,
        ] {
            assert!(app.apply_terminal_status(id, generation, status));
            assert!(!ready());
        }
        assert!(!app.apply_terminal_status(id, generation + 1, Status::CodexDone));
        assert!(!ready());
        assert!(app.apply_terminal_status(id, generation, Status::CodexDone));
        assert!(ready());
        {
            let sessions = state.sessions.lock().unwrap();
            let info = &sessions[id].info;
            assert_eq!(info.attention_source(), Some("backend_inference"));
            assert_eq!(info.attention_origin(), Some("codex_terminal"));
            assert_eq!(info.observed_status.as_deref(), Some("idle"));
        }
        assert!(app.apply_terminal_status(id, generation, Status::Working));
        assert!(!ready());
    }

    #[test]
    fn terminal_status_persists_manual_and_automatic_traces() {
        use crate::runtime::terminal_status::{BlockedKind, Reader, Status};
        let id = "terminal-status";
        let (_root, state, generation) = terminal_status_fixture(id);
        let app = SessionApplication::new(state.clone());
        let mut reader = Reader::default();
        for (frame, expected, expected_reason) in [
            ("state=idle:app=codex", Some("idle"), None),
            ("state=working:app=codex", Some("working"), None),
            (
                "state=blocked:app=codex:kind=permission",
                Some("needs_you"),
                Some(crate::session_types::AttentionReason::Approval),
            ),
            ("state=working:app=codex", Some("working"), None),
            (
                "state=blocked:app=codex:kind=question",
                Some("needs_you"),
                Some(crate::session_types::AttentionReason::Question),
            ),
            ("state=blocked:app=codex:kind=auth", Some("needs_you"), None),
            ("state=working:app=codex", Some("working"), None),
            ("state=done:app=codex", Some("idle"), None),
            ("state=working:app=codex", Some("working"), None),
            ("state=done:app=codex", Some("idle"), None),
            ("state=clear", None, None),
        ] {
            for status in reader.feed(format!("\x1b]7501;{frame}\x07").as_bytes()) {
                assert!(app.apply_terminal_status(id, generation, status));
            }
            let live = &state.sessions.lock().unwrap()[id].info;
            assert_eq!(live.attention.as_deref(), expected);
            assert_eq!(live.attention_reason, expected_reason);
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(saved.attention.as_deref(), expected);
        }
        assert!(!app.apply_terminal_status(
            id,
            generation + 1,
            Status::Blocked(BlockedKind::Permission)
        ));
        assert!(state.sessions.lock().unwrap()[id].info.attention.is_none());
        assert!(state.sessions.lock().unwrap()[id]
            .info
            .attention_reason
            .is_none());
    }

    #[test]
    fn terminal_status_never_replaces_explicit_attention_in_either_store() {
        for fixture in [terminal_status_fixture, antigravity_terminal_fixture] {
            use crate::runtime::terminal_status::{BlockedKind, Status};
            for (source, origin) in [
                ("agent", "direct_agent"),
                ("agent", "native_codex"),
                ("agent", "codex_terminal"),
                ("user", "user"),
                ("user", "codex_terminal"),
            ] {
                for live in [false, true] {
                    let id = "terminal-preserves-explicit";
                    let (_root, state, generation) = fixture(id);
                    let app = SessionApplication::new(state.clone());
                    assert!(app.apply_terminal_status(
                        id,
                        generation,
                        Status::Blocked(BlockedKind::Permission)
                    ));
                    if live {
                        let mut sessions = state.sessions.lock().unwrap();
                        let info = &mut sessions.get_mut(id).unwrap().info;
                        info.provenance.attention_source = Some(source.into());
                        info.provenance.attention_origin = Some(origin.into());
                    } else {
                        state
                            .workspace
                            .lock()
                            .unwrap()
                            .as_ref()
                            .unwrap()
                            .metadata
                            .mutate_session_optional(id, WriteScope::ATTENTION, |meta| {
                                meta.provenance.attention_source = Some(source.into());
                                meta.provenance.attention_origin = Some(origin.into());
                                meta.provenance.attention_updated_at =
                                    Some("2000-01-01T00:00:00Z".into());
                                Ok(true)
                            })
                            .unwrap();
                    }
                    for status in [
                        Status::Working,
                        Status::Unknown,
                        Status::Idle,
                        Status::Failed,
                    ] {
                        assert!(
                            !app.apply_terminal_status(id, generation, status),
                            "{source}/{origin}, live={live}, status={status:?} must stay protected"
                        );
                        assert_eq!(
                            state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                            Some("needs_you")
                        );
                        assert_eq!(
                            state
                                .workspace
                                .lock()
                                .unwrap()
                                .as_ref()
                                .unwrap()
                                .metadata
                                .read_session(id)
                                .unwrap()
                                .attention
                                .as_deref(),
                            Some("needs_you")
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn terminal_status_clear_respects_explicit_source_with_retained_origin() {
        use crate::runtime::terminal_status::{BlockedKind, Status};
        let id = "terminal-retained-origin";
        let (_root, state, generation) = terminal_status_fixture(id);
        let app = SessionApplication::new(state.clone());
        assert!(app.apply_terminal_status(
            id,
            generation,
            Status::Blocked(BlockedKind::Permission)
        ));
        for source in ["agent", "user"] {
            // Legacy writers may change only the source and retain the old origin.
            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(id)
                .unwrap()
                .info
                .provenance
                .attention_source = Some(source.into());
            assert!(!app.apply_terminal_status(id, generation, Status::Unknown));
            assert_eq!(
                state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                Some("needs_you")
            );
        }
    }

    #[test]
    fn terminal_status_supersedes_hook_and_ignores_late_permission_reports() {
        use crate::runtime::terminal_status::Status;
        let id = "terminal-late-hook";
        let (_root, state, generation) = terminal_status_fixture(id);
        let app = SessionApplication::new(state.clone());
        let hook = || AttentionMergeSignal {
            session_id: id.into(),
            observed_status: "waiting_for_input".into(),
            message: None,
            plan_path: metadata::PlanPathUpdate::Unchanged,
            timestamp: iso_now(),
            source: "codex_hook".into(),
            confidence: 1.0,
            observed_at: None,
            hook_receipt_sequence: None,
            reject_stale_observed_at: false,
            update_hook_timestamp: false,
            clear_pending_work_signal: true,
            require_alive: true,
            activate_work_hook: true,
            opencode_authority: None,
            debug_hint_mutation: None,
        };
        assert_eq!(
            app.apply_attention_signal(hook()),
            Ok(metadata::AttentionMergeResult::Accepted)
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention.as_deref(),
            Some("needs_you")
        );
        assert!(app.apply_terminal_status(id, generation, Status::Working));
        assert_eq!(
            app.apply_attention_signal(hook()),
            Ok(metadata::AttentionMergeResult::Ignored)
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention.as_deref(),
            Some("working")
        );
        assert!(app.apply_terminal_status(id, generation, Status::Unknown));
        assert_eq!(
            app.apply_attention_signal(hook()),
            Ok(metadata::AttentionMergeResult::Ignored)
        );
        assert!(state.sessions.lock().unwrap()[id].info.attention.is_none());
    }

    #[tokio::test]
    async fn attention_reason_distinguishes_verified_opencode_and_omits_legacy_or_historical() {
        use crate::session_types::AttentionReason;

        let root = tempfile::tempdir().unwrap();
        let id = "opencode-reason-lifecycle";
        let state = opencode_attention_state(root.path(), id);
        let app = SessionApplication::new(state.clone());

        // Permission-only wait -> Approval
        let mut perm = opencode_attention_signal("permission.asked", "waiting_for_input");
        perm.message = Some("OpenCode is asking for a permission decision".into());
        perm.observed_at = Some("2026-09-26T12:00:01.000000Z".into());
        app.report_attention(id, perm).await.unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_reason,
            Some(AttentionReason::Approval)
        );

        // Mixed permission + question wait on same session -> generic (None)
        let mut mixed = opencode_attention_signal("question.asked", "waiting_for_input");
        mixed.message = Some("OpenCode needs an answer or permission decision".into());
        mixed.observed_at = Some("2026-09-26T12:00:02.000000Z".into());
        app.report_attention(id, mixed).await.unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_reason,
            None
        );

        // Permission resolved, question remains -> Question
        let mut question = opencode_attention_signal("permission.replied", "waiting_for_input");
        question.message = Some("OpenCode is asking for an answer".into());
        question.observed_at = Some("2026-09-26T12:00:03.000000Z".into());
        app.report_attention(id, question).await.unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_reason,
            Some(AttentionReason::Question)
        );

        // Projection preserves reason for matching live metadata, omits when external metadata overwrites or session is dead.
        let (live_info, stored_meta) = {
            let live = state.sessions.lock().unwrap()[id].info.clone();
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            (live, stored)
        };
        let empty_codex_ids = std::collections::HashSet::new();
        let projected_live = crate::session_view::project_session_info(
            live_info.clone(),
            Some(&stored_meta),
            true,
            None,
            None,
            &empty_codex_ids,
        );
        assert_eq!(
            projected_live.attention_reason,
            Some(AttentionReason::Question)
        );

        let mut external_meta = stored_meta.clone();
        external_meta.provenance.attention_updated_at = Some("2026-09-26T12:05:00Z".into());
        let projected_external = crate::session_view::project_session_info(
            live_info.clone(),
            Some(&external_meta),
            true,
            None,
            None,
            &empty_codex_ids,
        );
        assert_eq!(projected_external.attention_reason, None);

        let mut external_source_meta = stored_meta.clone();
        external_source_meta.provenance.attention_source = Some("peon".into());
        assert_ne!(
            external_source_meta.provenance.attention_source,
            stored_meta.provenance.attention_source
        );
        let projected_external_source = crate::session_view::project_session_info(
            live_info.clone(),
            Some(&external_source_meta),
            true,
            None,
            None,
            &empty_codex_ids,
        );
        assert_eq!(projected_external_source.attention_reason, None);

        let mut external_origin_meta = stored_meta.clone();
        external_origin_meta.provenance.attention_origin = Some("metadata_patch".into());
        assert_ne!(
            external_origin_meta.provenance.attention_origin,
            stored_meta.provenance.attention_origin
        );
        let projected_external_origin = crate::session_view::project_session_info(
            live_info.clone(),
            Some(&external_origin_meta),
            true,
            None,
            None,
            &empty_codex_ids,
        );
        assert_eq!(projected_external_origin.attention_reason, None);

        let mut dead_info = live_info;
        dead_info.lifecycle = "dead".into();
        dead_info.status = "ended".into();
        let mut dead_meta = stored_meta.clone();
        dead_meta.lifecycle = "dead".into();
        dead_meta.status = "ended".into();
        let projected_dead = crate::session_view::project_session_info(
            dead_info,
            Some(&dead_meta),
            false,
            None,
            None,
            &empty_codex_ids,
        );
        assert_eq!(projected_dead.attention_reason, None);

        // Wait resolved -> None
        let mut resolved = opencode_attention_signal("question.replied", "working");
        resolved.message = None;
        resolved.observed_at = Some("2026-09-26T12:00:04.000000Z".into());
        app.report_attention(id, resolved).await.unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_reason,
            None
        );

        // Debug needs_you stays generic (None)
        app.apply_debug_attention(
            id,
            DebugAttentionSignal {
                attention: "needs_you".into(),
                message: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention_reason,
            None
        );
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
    }

    #[test]
    fn terminal_status_rejects_ended_foreign_and_failed_persistence() {
        use crate::runtime::terminal_status::Status;
        let id = "terminal-invalid-runtime";
        let (_root, state, generation) = terminal_status_fixture(id);
        let app = SessionApplication::new(state.clone());
        for (harness, lifecycle) in [("codex", "dead"), ("claude-code", "alive")] {
            let mut sessions = state.sessions.lock().unwrap();
            let info = &mut sessions.get_mut(id).unwrap().info;
            info.harness_id = Some(harness.into());
            info.lifecycle = lifecycle.into();
            drop(sessions);
            assert!(!app.apply_terminal_status(id, generation, Status::Working));
        }
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .info
            .harness_id = Some("codex".into());
        // A failed atomic replacement cannot publish a live status.
        let workspace = state.workspace.lock().unwrap();
        let path = workspace
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir()
            .join(format!("{id}.json"));
        std::fs::create_dir(path.with_extension("json.write-blocked")).unwrap();
        drop(workspace);
        assert!(!app.apply_terminal_status(id, generation, Status::Working));
        assert!(state.sessions.lock().unwrap()[id].info.attention.is_none());
    }

    #[test]
    fn terminal_status_preserves_attention_during_peon_and_input_inference() {
        for fixture in [terminal_status_fixture, antigravity_terminal_fixture] {
            use crate::runtime::terminal_status::{BlockedKind, Status};
            let id = "terminal-inference";
            let (_root, state, generation) = fixture(id);
            let app = SessionApplication::new(state.clone());
            for (status, expected) in [
                (Status::Blocked(BlockedKind::Permission), Some("needs_you")),
                (Status::Working, Some("working")),
                (Status::Unknown, None),
                (Status::Failed, Some("failed")),
            ] {
                assert!(app.apply_terminal_status(id, generation, status));
                let inference = crate::peon::PeonInference {
                    observed_status: Some("working".into()),
                    phase: None,
                    summary: Some("Updated summary".into()),
                    next_action: None,
                    needs_user_input: Some(true),
                    detected_question: Some("Question?".into()),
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
                let result = app.persist_peon_observation_for_test(
                    id,
                    Some(&inference),
                    None,
                    Some("Updated summary"),
                    &iso_now(),
                );
                assert!(result.inference_persisted);
                assert!(!app.persist_process_transition(
                    id,
                    Some(generation),
                    crate::runtime::observed_status::ProcessTransition::CommittedWorking
                ));
                let saved = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap();
                assert_eq!(saved.attention.as_deref(), expected);
                assert_eq!(saved.summary.as_deref(), Some("Updated summary"));
                assert!(saved.detected_question.is_none());
                assert_eq!(
                    state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                    expected
                );
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_status_flows_through_real_pty() {
        terminal_status_pty_fixture(false, false, "1.5.16").await;
        terminal_status_pty_fixture(true, true, "1.5.16").await;
        terminal_status_pty_fixture(true, true, "1.5.17").await;
        terminal_status_pty_fixture(true, false, "1.5.17").await;
        terminal_status_pty_fixture(true, true, "1.5.18").await;
        terminal_status_pty_fixture(true, false, "1.5.18").await;
        terminal_status_pty_fixture(true, true, "1.5.25").await;
        terminal_status_pty_fixture(true, false, "1.5.25").await;
    }

    #[cfg(unix)]
    async fn terminal_status_pty_fixture(antigravity: bool, qualified: bool, version: &str) {
        use crate::runtime::session_runtime::{
            start_session_runtime, RuntimeCommand, SessionRuntime,
        };
        let id = if antigravity {
            "antigravity-real-pty"
        } else {
            "terminal-real-pty"
        };
        let (root, state, _) = if antigravity {
            antigravity_terminal_fixture(id)
        } else {
            terminal_status_fixture(id)
        };
        let redraw = antigravity && qualified && matches!(version, "1.5.17" | "1.5.18" | "1.5.25");
        let ends_idle = redraw && version == "1.5.25";
        let native = if ends_idle { "idle" } else { "working" };
        let quota_last = version == "1.5.18";
        let cols = if redraw { 40 } else { 80 };
        let (mut runtime, control_rx) = SessionRuntime::live(24, cols);
        runtime.terminal_status_fixture = antigravity && qualified;
        let control = runtime.control_tx.clone();
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime = runtime;
            handle.kill_tx = kill_tx.clone();
        }
        // Fake emitter only: exercise production ingestion without launching a coding harness.
        let quota = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 98h27m17s.\r\n";
        let ran = "\x1b[32m●\x1b[m \x1b[1;33mRan\x1b[m 2 commands \x1b[37m(git status)\x1b[m\r\n";
        // Both rows exceed the narrow terminal width. A short row flushes
        // the wrap buffer before the projection reads the retained lines.
        let mut rows = match (redraw, quota_last) {
            (true, true) => format!("\r\n{ran}{quota}.\r\n"),
            (true, false) => format!("\r\n{quota}{ran}.\r\n"),
            _ => String::new(),
        };
        if ends_idle {
            rows.push_str("\x1b]7501;state=idle:app=antigravity\x07");
        }
        let script = format!(
            r"import os, signal, tty
signal.alarm(10)
tty.setraw(0)
os.write(1, b'\x1b]7501;state=blocked:app=codex:kind=permission\x07BLOCKED')
os.read(0,1)
os.write(1, b'\x1b]7501;state=working:app=codex\x1b\\' + {rows}.encode() + b'WORKING')
os.read(0,1)",
            rows = serde_json::to_string(&rows).unwrap()
        );
        let command = if antigravity {
            use std::os::unix::fs::PermissionsExt;
            let executable = root.path().join("fake-native-status");
            let header = format!("#!/usr/bin/python3\nimport os, sys\nif '--version' in sys.argv:\n print('{version}'); sys.exit(0)\n");
            let env_check = if qualified {
                "assert os.environ.get('AGY_CLI_OSC7501') == 'on'\nassert os.environ.get('AGY_CLI_OSC7501_MESSAGES') == 'brief'\n"
            } else {
                ""
            };
            std::fs::write(
                &executable,
                format!(
                    "{header}{env_check}{}",
                    script.replace(":app=codex", ":app=antigravity")
                ),
            )
            .unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
            harness::CommandSpec {
                program: executable.to_str().unwrap().into(),
                args: vec![],
                cwd: root.path().display().to_string(),
            }
        } else {
            harness::CommandSpec {
                program: "/usr/bin/python3".into(),
                args: vec!["-u".into(), "-c".into(), script.into()],
                cwd: root.path().display().to_string(),
            }
        };
        start_session_runtime(
            state.clone(),
            crate::runtime::session_runtime::SessionRuntimeLaunch {
                id: id.into(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx: output,
                kill_rx,
                initial_size: portable_pty::PtySize {
                    rows: 24,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();
        wait_for_pty_delivery_output(&mut events, "BLOCKED").await;
        let emitting = !antigravity || qualified;
        if emitting {
            assert_eq!(
                state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                Some("needs_you")
            );
        } else {
            assert!(
                !state.sessions.lock().unwrap()[id]
                    .runtime
                    .terminal_status_active
            );
            assert_ne!(
                state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                Some("needs_you")
            );
        }
        control
            .send(RuntimeCommand::Input {
                data: "y".into(),
                accepted: None,
            })
            .await
            .unwrap();
        wait_for_pty_delivery_output(&mut events, "WORKING").await;
        if emitting {
            assert_eq!(
                state.sessions.lock().unwrap()[id].info.attention.as_deref(),
                Some(native)
            );
            assert_eq!(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap()
                    .attention
                    .as_deref(),
                Some(native)
            );
        }
        if redraw {
            let listed = crate::session_projection::SessionProjection::new(state.clone())
                .list()
                .unwrap();
            let row = listed.iter().find(|row| row.id == id).unwrap();
            assert_eq!(row.at_usage_limit, Some(quota_last));
            assert_eq!(
                row.attention.as_deref(),
                Some(if quota_last { "capped" } else { native })
            );
        }
        kill_tx.send(true).unwrap();
    }

    #[test]
    fn equal_time_hook_attention_uses_receive_sequence() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "equal-time-hook-sequence";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Hook sequence",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = "copilot".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let observed_at = parse_hook_observed_at("2026-10-03T05:00:00.000000Z").unwrap();
        let apply = |status: &str, sequence| {
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: status.into(),
                message: None,
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-10-03T05:00:00Z".into(),
                source: "agent".into(),
                confidence: 1.0,
                observed_at: Some(observed_at),
                hook_receipt_sequence: Some(sequence),
                reject_stale_observed_at: true,
                update_hook_timestamp: true,
                clear_pending_work_signal: false,
                require_alive: false,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: None,
            })
        };

        assert_eq!(
            apply("waiting_for_input", 1),
            Ok(metadata::AttentionMergeResult::Accepted)
        );
        assert_eq!(
            apply("working", 2),
            Ok(metadata::AttentionMergeResult::Accepted)
        );
        assert_eq!(
            apply("waiting_for_input", 1),
            Ok(metadata::AttentionMergeResult::Ignored)
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .observed_status
                .as_deref(),
            Some("working")
        );
    }

    #[test]
    fn attention_merge_application_mirrors_accepted_hook_and_clears_pending_work() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-merge-hook";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.pending_work_signal =
            Some(crate::runtime::session_runtime::arm_pending_work_signal(
                "y",
                tokio::time::Instant::now(),
                std::time::Duration::ZERO,
            ));
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let result =
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "waiting_for_input".into(),
                message: Some("question".into()),
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-01-01T00:00:00Z".into(),
                source: "agent".into(),
                confidence: 1.0,
                observed_at: Some(parse_hook_observed_at("2026-01-01T00:00:01.000000Z").unwrap()),
                hook_receipt_sequence: None,
                reject_stale_observed_at: true,
                update_hook_timestamp: true,
                clear_pending_work_signal: true,
                require_alive: false,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: None,
            });

        assert_eq!(result, Ok(metadata::AttentionMergeResult::Accepted));
        let sessions = state.sessions.lock().unwrap();
        let live = sessions.get(id).unwrap();
        assert!(live.pending_work_signal.is_none());
        assert_eq!(live.info.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            live.runtime.last_hook_attention_at.unwrap().to_rfc3339(),
            "2026-01-01T00:00:01+00:00"
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .attention
                .as_deref(),
            Some("needs_you")
        );
    }

    #[test]
    fn attention_merge_application_rejects_codex_hook_without_live_session_handle() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-merge-codex-no-handle";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let result =
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "waiting_for_input".into(),
                message: Some("late hook".into()),
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-01-01T00:00:00Z".into(),
                source: "codex_hook".into(),
                confidence: 1.0,
                observed_at: None,
                hook_receipt_sequence: None,
                reject_stale_observed_at: false,
                update_hook_timestamp: true,
                clear_pending_work_signal: true,
                require_alive: true,
                activate_work_hook: true,
                opencode_authority: None,
                debug_hint_mutation: None,
            });

        assert_eq!(result, Err(SessionError::Conflict));
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .observed_status
                .as_deref(),
            None
        );
    }

    #[test]
    fn attention_merge_application_ignores_stale_hook_without_mutating_either_store() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-merge-stale";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.runtime.last_hook_attention_at =
            Some(parse_hook_observed_at("2026-01-01T00:00:02.000000Z").unwrap());
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let result =
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "working".into(),
                message: Some("stale".into()),
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-01-01T00:00:00Z".into(),
                source: "agent".into(),
                confidence: 1.0,
                observed_at: Some(parse_hook_observed_at("2026-01-01T00:00:01.000000Z").unwrap()),
                hook_receipt_sequence: None,
                reject_stale_observed_at: true,
                update_hook_timestamp: true,
                clear_pending_work_signal: true,
                require_alive: false,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: None,
            });

        assert_eq!(result, Ok(metadata::AttentionMergeResult::Ignored));
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .summary
            .is_none());
        assert!(state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .unwrap()
            .info
            .summary
            .is_none());
    }

    #[test]
    fn attention_merge_application_debug_options_preserve_hook_bookkeeping() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-merge-debug";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.pending_work_signal =
            Some(crate::runtime::session_runtime::arm_pending_work_signal(
                "y",
                tokio::time::Instant::now(),
                std::time::Duration::ZERO,
            ));
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let result =
            SessionApplication::new(state.clone()).apply_attention_signal(AttentionMergeSignal {
                session_id: id.into(),
                observed_status: "waiting_for_input".into(),
                message: None,
                plan_path: metadata::PlanPathUpdate::Unchanged,
                timestamp: "2026-01-01T00:00:00Z".into(),
                source: "debug".into(),
                confidence: 0.0,
                observed_at: None,
                hook_receipt_sequence: None,
                reject_stale_observed_at: false,
                update_hook_timestamp: false,
                clear_pending_work_signal: false,
                require_alive: true,
                activate_work_hook: false,
                opencode_authority: None,
                debug_hint_mutation: Some(DebugHintMutation::Preserve),
            });

        assert_eq!(result, Ok(metadata::AttentionMergeResult::Accepted));
        let sessions = state.sessions.lock().unwrap();
        let live = sessions.get(id).unwrap();
        assert!(live.pending_work_signal.is_some());
        assert!(live.runtime.last_hook_attention_at.is_none());
        assert_eq!(live.info.attention_source(), Some("debug"));
    }

    #[test]
    fn attention_merge_application_keeps_live_and_persisted_winners_together() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-merge-concurrent";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let calls = [("waiting_for_input", "A"), ("blocked", "B")]
            .into_iter()
            .map(|(status, message)| {
                let state = state.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    SessionApplication::new(state).apply_attention_signal(AttentionMergeSignal {
                        session_id: id.into(),
                        observed_status: status.into(),
                        message: Some(message.into()),
                        plan_path: metadata::PlanPathUpdate::Unchanged,
                        timestamp: "2026-01-01T00:00:00Z".into(),
                        source: "agent".into(),
                        confidence: 1.0,
                        observed_at: None,
                        hook_receipt_sequence: None,
                        reject_stale_observed_at: false,
                        update_hook_timestamp: false,
                        clear_pending_work_signal: true,
                        require_alive: false,
                        activate_work_hook: false,
                        opencode_authority: None,
                        debug_hint_mutation: None,
                    })
                })
            })
            .collect::<Vec<_>>();
        for call in calls {
            assert_eq!(
                call.join().unwrap(),
                Ok(metadata::AttentionMergeResult::Accepted)
            );
        }

        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        let sessions = state.sessions.lock().unwrap();
        let live = &sessions.get(id).unwrap().info;
        assert_eq!(
            live.observed_status.as_deref(),
            persisted.observed_status.as_deref()
        );
        assert_eq!(live.attention.as_deref(), persisted.attention.as_deref());
        assert_eq!(live.summary.as_deref(), persisted.summary.as_deref());
    }

    #[test]
    fn persist_terminal_size_writes_authoritative_size_during_ending() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "terminal-size-application".to_string();
        let mut info = crate::test_support::test_session_info(
            id.clone(),
            "Terminal size",
            root.path().display().to_string(),
            "ended",
            "before",
        );
        info.lifecycle_phase = "ending".into();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            SessionHandle {
                info,
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(40, 120),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        SessionApplication::new(state.clone()).persist_terminal_size(&id, true);

        let workspace = state.workspace.lock().unwrap();
        assert_eq!(
            workspace.as_ref().unwrap().metadata.read_terminal_size(&id),
            Some((120, 40))
        );
    }

    #[test]
    fn persist_output_recency_applies_monotonic_timestamps() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "output-recency-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Output recency",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.last_output_at = Some("2026-07-29T10:00:00Z".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let application = SessionApplication::new(state.clone());

        application.persist_test_output_recency(id, "2026-07-29T10:00:01Z".into());
        application.persist_test_output_recency(id, "2026-07-29T10:00:01Z".into());
        application.persist_test_output_recency(id, "2026-07-29T09:59:59Z".into());

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored.last_output_at.as_deref(),
            Some("2026-07-29T10:00:01Z")
        );
    }

    #[test]
    fn persist_output_recency_writes_new_timestamp_without_existing_value() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "output-recency-new";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Output recency",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        SessionApplication::new(state.clone())
            .persist_test_output_recency(id, "2026-07-29T10:00:00Z".into());

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored.last_output_at.as_deref(),
            Some("2026-07-29T10:00:00Z")
        );
    }

    #[test]
    fn persist_output_recency_replaces_malformed_stored_timestamp() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "output-recency-malformed-stored";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Output recency",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.last_output_at = Some("not-a-timestamp".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        SessionApplication::new(state.clone())
            .persist_test_output_recency(id, "2026-07-29T10:00:00Z".into());

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored.last_output_at.as_deref(),
            Some("2026-07-29T10:00:00Z")
        );
    }

    #[test]
    fn persist_output_recency_ignores_malformed_incoming_timestamp() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "output-recency-malformed-incoming";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Output recency",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.last_output_at = Some("2026-07-29T10:00:00Z".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        SessionApplication::new(state.clone())
            .persist_test_output_recency(id, "not-a-timestamp".into());

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored.last_output_at.as_deref(),
            Some("2026-07-29T10:00:00Z")
        );
    }

    #[test]
    fn persist_output_recency_ignores_missing_workspace_and_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        application.persist_test_output_recency("missing", "2026-07-29T10:00:00Z".into());
        *state.workspace.lock().unwrap() = None;
        application.persist_test_output_recency("missing", "2026-07-29T10:00:01Z".into());
    }

    fn assert_output_recency_publication_case(change: &str) {
        use crate::metadata::atomic_write::testing::{install, SyncPoint};
        use std::time::Duration;

        const ID: &str = "staged-output-recency";
        const TIMESTAMP: &str = "2026-11-19T08:00:00Z";
        const NEWER: &str = "2026-11-19T09:00:00Z";

        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let metadata = crate::test_support::test_session_metadata(
            ID, "Original", ".", "running", "now", "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let app = SessionApplication::new(state.clone());
        let target = app.capture_test_output_recency(ID).unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let write = std::thread::spawn(move || {
            let mut entered_tx = Some(entered_tx);
            let _hook = install(move |event, _| {
                if event == SyncPoint::File {
                    if let Some(tx) = entered_tx.take() {
                        let _ = tx.send(());
                        let _ = release_rx.recv_timeout(Duration::from_secs(10));
                    }
                }
                Ok(())
            });
            app.persist_output_recency(target, TIMESTAMP.into());
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            match change {
                "reopen" => ws.metadata = ws.metadata.reopen_with_shared_workspace_memory(),
                "resume" => {
                    state.sessions.lock().unwrap().get_mut(ID).unwrap().runtime =
                        crate::runtime::session_runtime::SessionRuntime::detached_test();
                }
                "delete" => ws.metadata.delete_session(ID).unwrap(),
                "revision" | "newer" => {
                    ws.metadata
                        .mutate_session(ID, WriteScope::NONE, |record| {
                            record.label = "Concurrent change".into();
                            if change == "newer" {
                                record.last_output_at = Some(NEWER.into());
                            }
                            Ok(())
                        })
                        .unwrap();
                }
                _ => unreachable!(),
            }
        }
        release_tx.send(()).unwrap();
        write.join().unwrap();
        let workspace = state.workspace.lock().unwrap();
        let record = workspace.as_ref().unwrap().metadata.read_session(ID);
        match change {
            "delete" => assert!(record.is_none()),
            "revision" | "newer" => {
                let record = record.unwrap();
                assert_eq!(record.label, "Concurrent change");
                assert_eq!(
                    record.last_output_at.as_deref(),
                    Some(if change == "newer" { NEWER } else { TIMESTAMP })
                );
            }
            _ => assert_eq!(record.unwrap().last_output_at, None, "{change}"),
        }
    }

    #[test]
    fn output_recency_publication_revalidates_ownership_and_retries_revision_conflicts() {
        for change in ["reopen", "resume", "delete", "revision", "newer"] {
            assert_output_recency_publication_case(change);
        }
    }

    #[test]
    fn output_recency_sync_errors_preserve_the_rename_cutoff() {
        use crate::metadata::atomic_write::testing::install;
        #[cfg(unix)]
        use crate::metadata::atomic_write::testing::SyncPoint;
        #[cfg(unix)]
        use std::{cell::Cell, rc::Rc};

        const ID: &str = "failed-output-recency-sync";
        const TIMESTAMP: &str = "2026-11-19T08:00:00Z";
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let metadata =
            crate::test_support::test_session_metadata(ID, "Output", ".", "running", "now", "now");
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let app = SessionApplication::new(state.clone());

        let read_timestamp = || {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(ID)
                .unwrap()
                .last_output_at
        };
        {
            let _hook = install(|_, _| Err(std::io::Error::other("recency file sync failed")));
            app.persist_test_output_recency(ID, TIMESTAMP.into());
        }
        assert_eq!(read_timestamp(), None);

        #[cfg(unix)]
        {
            let stages = Rc::new(Cell::new(0));
            let hook_stages = stages.clone();
            let _hook = install(move |point, _| match point {
                SyncPoint::File => {
                    hook_stages.set(hook_stages.get() + 1);
                    Ok(())
                }
                SyncPoint::Directory => Err(std::io::Error::other("recency directory sync failed")),
            });
            app.persist_test_output_recency(ID, TIMESTAMP.into());
            assert_eq!(read_timestamp().as_deref(), Some(TIMESTAMP));
            assert_eq!(
                stages.get(),
                1,
                "published writes must not retry after directory sync failure"
            );
        }
    }

    #[tokio::test]
    async fn report_attention_application_seam_ignores_stale_signal() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-stale-application";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.observed_status = Some("working".into());
        meta.attention = Some("working".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.runtime.accepted_input_at =
            Some(parse_hook_observed_at("2026-08-22T08:00:01.000000Z").unwrap());
        state.sessions.lock().unwrap().insert(id.into(), handle);

        SessionApplication::new(state.clone())
            .report_attention(
                id,
                AttentionSignal {
                    status: "waiting_for_input".into(),
                    message: Some("old".into()),
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    observed_at: Some("2026-08-22T08:00:00.000000Z".into()),
                    cwd: Some("/stale".into()),
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                    report_token: None,
                },
            )
            .await
            .unwrap();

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
        assert_eq!(state.peon.reported_cwd.read().unwrap().get(id), None);
    }

    #[tokio::test]
    async fn report_attention_application_seam_returns_persistence_failure() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "attention-persist-failure";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Attention",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        std::fs::create_dir_all(
            root.path()
                .join(".orkworks-test/sessions/attention-persist-failure.json.write-blocked"),
        )
        .unwrap();

        let result = SessionApplication::new(state)
            .report_attention(
                id,
                AttentionSignal {
                    status: "waiting_for_input".into(),
                    message: Some("not persisted".into()),
                    plan_path: metadata::PlanPathUpdate::Unchanged,
                    observed_at: None,
                    cwd: None,
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                    report_token: None,
                },
            )
            .await;

        assert!(matches!(
            result,
            Err(SessionError::Internal("application operation failed"))
        ));
    }

    #[tokio::test]
    async fn select_plan_application_seam_rejects_unresolvable_path() {
        let Some(home) =
            isolated_session_plan_home("select_plan_application_seam_rejects_unresolvable_path")
                .await
        else {
            return;
        };
        let root = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(root.path()).unwrap();
        std::fs::write(home.join("outside-plan.md"), "# outside\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "plan-rejected-application";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Plan",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.cwd = root.path().display().to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        for printed_path in ["../outside-plan.md", "~/outside-plan.md"] {
            let result = SessionApplication::new(state.clone())
                .select_plan_with_home(
                    id,
                    PlanSelection {
                        printed_path: printed_path.into(),
                    },
                    Some(home.clone()),
                )
                .await;

            assert!(
                matches!(result, Err(SessionError::Conflict)),
                "{printed_path}"
            );
        }

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert!(stored.plan_path.is_none());
        assert!(!state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .iter()
            .any(|event| event.event_type == "session.plan_selected_by_user"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn select_plan_rejects_malformed_windows_aliases_without_mutation() {
        let Some(home) = isolated_session_plan_home(
            "select_plan_rejects_malformed_windows_aliases_without_mutation",
        )
        .await
        else {
            return;
        };
        let root = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(root.path()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "malformed-windows-plan-alias";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Plan",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.cwd = root.path().display().to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        for printed_path in [
            "//C:/repo/specs/plan.md",
            "/1:/repo/specs/plan.md",
            "/C:relative/specs/plan.md",
            "/C|/repo/specs/plan.md",
        ] {
            let before_session = serde_json::to_value(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap(),
            )
            .unwrap();
            let before_events = serde_json::to_value(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_events(id),
            )
            .unwrap();

            let result = SessionApplication::new(state.clone())
                .select_plan_with_home(
                    id,
                    PlanSelection {
                        printed_path: printed_path.into(),
                    },
                    Some(home.clone()),
                )
                .await;

            assert!(
                matches!(result, Err(SessionError::Conflict)),
                "{printed_path}"
            );
            let after_session = serde_json::to_value(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap(),
            )
            .unwrap();
            let after_events = serde_json::to_value(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_events(id),
            )
            .unwrap();
            assert_eq!(after_session, before_session, "{printed_path}");
            assert_eq!(after_events, before_events, "{printed_path}");
        }
    }

    #[tokio::test]
    async fn select_plan_application_seam_persists_user_selected_reference_and_event() {
        let Some(home) = isolated_session_plan_home(
            "select_plan_application_seam_persists_user_selected_reference_and_event",
        )
        .await
        else {
            return;
        };
        let root = home.join("workspace/repo");
        std::fs::create_dir_all(root.join("docs/superpowers/plans")).unwrap();
        std::fs::create_dir_all(root.join("docs/superpowers/specs")).unwrap();
        std::fs::write(root.join("docs/superpowers/plans/task.md"), "# task").unwrap();
        std::fs::write(root.join("docs/superpowers/specs/selected.md"), "# spec").unwrap();
        git2::Repository::init(&root).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&root);
        let id = "plan-application";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Plan",
            root.display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.cwd = root.display().to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        SessionApplication::new(state.clone())
            .select_plan_with_home(
                id,
                PlanSelection {
                    printed_path: "docs/superpowers/plans/task.md".into(),
                },
                Some(home.clone()),
            )
            .await
            .unwrap();

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            stored.plan_path.as_ref().unwrap().source,
            metadata::PlanSource::UserSelected
        );
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .iter()
            .any(|event| event.event_type == "session.plan_selected_by_user"));

        SessionApplication::new(state.clone())
            .select_plan_with_home(
                id,
                PlanSelection {
                    printed_path: "~/workspace/repo/docs/superpowers/specs/selected.md".into(),
                },
                Some(home),
            )
            .await
            .unwrap();

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        let reference = stored.plan_path.as_ref().unwrap();
        assert_eq!(reference.source, metadata::PlanSource::UserSelected);
        assert_eq!(
            Path::new(&reference.relative_path),
            Path::new("docs/superpowers/specs/selected.md")
        );
        assert_eq!(
            reference.worktree_root,
            Some(root.canonicalize().unwrap().display().to_string())
        );
    }

    #[tokio::test]
    async fn delete_session_application_workflow_kills_a_live_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "delete-application";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Delete",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        SessionApplication::new(state.clone())
            .delete_session(id)
            .await
            .unwrap();

        assert_eq!(state.sessions.lock().unwrap()[id].info.status, "running");
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.lifecycle_phase,
            "ending"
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
        assert_eq!(stored.status, "running");
        assert_eq!(stored.pending_terminal_status.as_deref(), Some("killed"));
    }

    #[tokio::test]
    async fn forget_session_application_rejects_a_live_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "forget-live-application";
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        let result = SessionApplication::new(state).forget_session(id).await;

        assert!(matches!(result, Err(SessionError::ConflictWithMessage(_))));
    }

    #[tokio::test]
    async fn forget_session_application_deletes_metadata_events_and_last_active() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "forget-application";
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            store.write_session(&crate::test_support::test_session_metadata(
                id,
                "Forget",
                root.path().display().to_string(),
                "ended",
                "before",
                "before",
            ));
            store.append_event(
                id,
                &metadata::Event {
                    event_type: "test.event".into(),
                    timestamp: "now".into(),
                    status: "ended".into(),
                    observed_status: None,
                    confidence: None,
                    summary: None,
                    source: None,
                    recommendation_id: None,
                },
            );
            store.write_workspace_memory(&metadata::WorkspaceMemory {
                last_active_session_id: Some(id.into()),
                last_active_at: Some("now".into()),
                active_harness_ids: vec![],
                active_harness_revision: 0,
            });
        }

        SessionApplication::new(state.clone())
            .forget_session(id)
            .await
            .unwrap();

        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        assert!(!store.session_file_exists(id).unwrap());
        assert!(store.read_events(id).is_empty());
        assert_eq!(
            store
                .read_workspace_memory()
                .unwrap()
                .last_active_session_id,
            None
        );
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[tokio::test]
    async fn forget_session_application_rejects_unreadable_metadata() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "forget-failure-application";
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&crate::test_support::test_session_metadata(
                id,
                "Forget",
                root.path().display().to_string(),
                "ended",
                "before",
                "before",
            ));
            let session_path = store.sessions_dir().join(format!("{id}.json"));
            std::fs::remove_file(&session_path).unwrap();
            std::fs::create_dir(&session_path).unwrap();
        }

        let result = SessionApplication::new(state).forget_session(id).await;

        assert_eq!(
            result,
            Err(SessionError::ConflictWithMessage(
                "Session metadata unavailable; deletion was not performed"
            ))
        );
    }

    #[test]
    fn set_active_session_application_preserves_active_harnesses() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_workspace_memory(&metadata::WorkspaceMemory {
                last_active_session_id: Some("before-session".into()),
                last_active_at: Some("before-time".into()),
                active_harness_ids: vec!["codex".into(), "claude".into()],
                active_harness_revision: 0,
            });

        SessionApplication::new(state.clone())
            .set_active_session("after-session")
            .unwrap();

        let memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert_eq!(
            memory.last_active_session_id.as_deref(),
            Some("after-session")
        );
        assert_eq!(memory.active_harness_ids, vec!["codex", "claude"]);
        assert_ne!(memory.last_active_at.as_deref(), Some("before-time"));
        assert!(memory.last_active_at.is_some());
    }

    #[test]
    fn set_active_harnesses_application_preserves_active_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "active-harness-unregistered-session";
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.metadata_source = Some("peon".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        let before = serde_json::to_value(&handle.info).unwrap();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::prompt_authority::registry().remove(id);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_workspace_memory(&metadata::WorkspaceMemory {
                last_active_session_id: Some("active-session".into()),
                last_active_at: Some("before-time".into()),
                active_harness_ids: vec!["copilot".into()],
                active_harness_revision: 0,
            });

        SessionApplication::new(state.clone())
            .set_active_harnesses(vec!["opencode".into(), "claude-code".into()])
            .unwrap();

        let memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert_eq!(
            memory.last_active_session_id.as_deref(),
            Some("active-session")
        );
        assert_eq!(memory.active_harness_ids, vec!["opencode", "claude-code"]);
        assert_ne!(memory.last_active_at.as_deref(), Some("before-time"));
        assert!(memory.last_active_at.is_some());
        assert_eq!(
            serde_json::to_value(&state.sessions.lock().unwrap()[id].info).unwrap(),
            before,
            "disabling a tool must retain attention without launch authority",
        );
    }

    #[test]
    fn disabling_multiple_prompt_harnesses_revokes_authority_and_preserves_user_tuples() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let workspace_str = root.path().display().to_string();
        let authority = crate::runtime::prompt_authority::registry();

        let cases = [
            (
                "multi-disable-claude",
                "claude-code",
                "claude_hook",
                Some("gen-claude"),
            ),
            (
                "multi-disable-copilot-user",
                "copilot",
                "user",
                Some("gen-copilot"),
            ),
            ("multi-disable-codex", "codex", "peon", None),
        ];
        for (id, harness, source, generation) in cases {
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                id,
                &workspace_str,
                "running",
                "now",
                "now",
            );
            metadata.harness = harness.into();
            metadata.lifecycle = "alive".into();
            metadata.lifecycle_phase = "active".into();
            metadata.metadata_source = source.into();
            metadata.observed_status = Some("waiting_for_input".into());
            metadata.attention = Some("needs_you".into());
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);

            let mut handle = attention_test_handle(id, root.path());
            handle.info.harness = Some(harness.into());
            handle.info.harness_id = Some(harness.into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            handle.info.metadata_source = Some(source.into());
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.attention = Some("needs_you".into());
            state.sessions.lock().unwrap().insert(id.into(), handle);

            if let Some(generation) = generation {
                authority.issue_with_native_id(id, harness, generation, Some("native"));
                assert!(authority.activate(id, harness, generation, "native"));
            }
        }
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_workspace_memory(&metadata::WorkspaceMemory {
                active_harness_ids: vec!["claude-code".into(), "copilot".into(), "codex".into()],
                active_harness_revision: 0,
                ..metadata::WorkspaceMemory::default()
            });

        let saved = SessionApplication::new(state.clone())
            .set_active_harnesses_at(vec!["codex".into()], 0)
            .unwrap();
        assert_eq!(saved.active_harness_ids, vec!["codex"]);
        assert_eq!(saved.active_harness_revision, 1);

        assert!(!authority.is_active("multi-disable-claude"));
        assert!(!authority.is_active("multi-disable-copilot-user"));
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let claude_meta = store.read_session("multi-disable-claude").unwrap();
            assert_eq!(claude_meta.attention, None);
            assert_eq!(claude_meta.observed_status, None);
            let copilot_meta = store.read_session("multi-disable-copilot-user").unwrap();
            assert_eq!(copilot_meta.attention_source(), "user");
            assert_eq!(copilot_meta.attention.as_deref(), Some("needs_you"));
            let codex_meta = store.read_session("multi-disable-codex").unwrap();
            assert_eq!(codex_meta.attention.as_deref(), Some("needs_you"));
        }
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions["multi-disable-claude"].info.attention, None);
        assert_eq!(
            sessions["multi-disable-copilot-user"]
                .info
                .attention
                .as_deref(),
            Some("needs_you")
        );
        assert_eq!(
            sessions["multi-disable-codex"].info.attention.as_deref(),
            Some("needs_you")
        );
        authority.remove("multi-disable-claude");
        authority.remove("multi-disable-copilot-user");
    }

    #[test]
    fn active_harness_writes_require_the_current_revision_and_normalize_missing_ids() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        assert_eq!(
            application.set_active_harnesses_at(vec!["codex".into(), "deleted-custom".into()], 0),
            Err(SessionError::BadRequest(
                "The selected coding tool is no longer available."
            ))
        );
        assert_eq!(
            application.set_active_harnesses_at(vec!["gemini".into()], 0),
            Err(SessionError::BadRequest(
                "The selected coding tool is retired and cannot be enabled."
            ))
        );

        let first = application
            .set_active_harnesses_at(vec!["codex".into()], 0)
            .unwrap();
        assert_eq!(first.active_harness_revision, 1);
        assert_eq!(first.active_harness_ids, vec!["codex"]);

        let alias = application
            .set_active_harnesses_at(vec!["gh-copilot".into()], 1)
            .unwrap();
        assert_eq!(alias.active_harness_revision, 2);
        assert_eq!(alias.active_harness_ids, vec!["copilot"]);

        assert_eq!(
            application.set_active_harnesses_at(vec!["claude-code".into()], 0),
            Err(SessionError::Conflict)
        );
        let memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert_eq!(memory.active_harness_ids, vec!["copilot"]);
        assert_eq!(memory.active_harness_revision, 2);
    }

    #[test]
    fn set_active_harnesses_rejects_selections_above_the_cap() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        let oversized = vec!["codex".to_string(); MAX_ACTIVE_HARNESS_IDS + 1];
        assert_eq!(
            application.set_active_harnesses_at(oversized, 0),
            Err(SessionError::BadRequest(
                "Too many coding tools were selected."
            ))
        );

        let memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap_or_default();
        assert_eq!(memory.active_harness_ids, Vec::<String>::new());
        assert_eq!(memory.active_harness_revision, 0);
    }

    #[test]
    fn active_memory_commands_conflict_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let application = SessionApplication::new(state);

        assert_eq!(
            application.set_active_session("session"),
            Err(SessionError::Conflict)
        );
        assert_eq!(
            application.set_active_harnesses(vec!["codex".into()]),
            Err(SessionError::Conflict)
        );
    }

    #[tokio::test]
    async fn plan_review_application_submits_prompt_and_records_event() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("specs")).unwrap();
        std::fs::write(root.path().join("specs/plan.md"), "# plan").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "plan-review-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Plan review",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.plan_path = Some("specs/plan.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut handle = attention_test_handle(id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let application = SessionApplication::new(state.clone());
        let mut request =
            tokio::spawn(async move { application.request_document_review(id, None, None).await });
        let crate::runtime::session_runtime::RuntimeCommand::Input { data, accepted } = (tokio::select! {
            command = control_rx.recv() => command.unwrap(),
            response = &mut request => panic!("review request returned {:?} before reaching the PTY", response.unwrap()),
        }) else {
            panic!("expected terminal input");
        };
        assert_eq!(
            data,
            "Please review the plan or specification at specs/plan.md. Delegate this review to a subagent if you can; otherwise review it yourself. Check for missing requirements, risky assumptions, and unclear steps, then report the findings.\r"
        );
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .is_empty());
        accepted.unwrap().send(Ok(())).unwrap();

        assert_eq!(request.await.unwrap(), Ok(()));
        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id);
        assert!(events
            .iter()
            .any(|event| event.event_type == "plan_review_requested"));
    }

    #[tokio::test]
    async fn plan_review_application_rejects_invalid_references_and_input_delivery() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "plan-review-rejected";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Plan review",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let application = SessionApplication::new(state.clone());

        assert!(application
            .request_document_review(id, None, None)
            .await
            .is_err());

        let plan = root.path().join("plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let mut metadata = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        metadata.plan_path = Some("plan.md".into());
        metadata.lifecycle = "ended".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        assert!(application
            .request_document_review(id, None, None)
            .await
            .is_err());

        metadata.lifecycle = "alive".into();
        metadata.plan_path = Some("missing.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        assert!(application
            .request_document_review(id, None, None)
            .await
            .is_err());

        metadata.plan_path = Some("plan.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));
        assert!(application
            .request_document_review(id, None, None)
            .await
            .is_err());
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(id)
            .is_empty());
    }

    #[tokio::test]
    async fn debug_attention_application_maps_needs_you_and_updates_live_state() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "debug-attention-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Debug attention",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));

        let application = SessionApplication::new(state.clone());
        assert_eq!(
            application
                .apply_debug_attention(
                    id,
                    DebugAttentionSignal {
                        attention: "needs_you".into(),
                        message: Some("Answer required".into()),
                    },
                )
                .await,
            Ok(metadata::AttentionMergeResult::Accepted)
        );

        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            persisted.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(persisted.attention_source(), "debug");
        assert_eq!(persisted.attention_confidence(), 0.0);
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.summary.as_deref(),
            Some("Answer required")
        );
    }

    #[tokio::test]
    async fn ending_snapshot_uses_attention_provenance_instead_of_work_provenance() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "split-ending-snapshot";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Session",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.observed_status = Some("waiting_for_input".into());
        meta.metadata_source = "peon".into();
        meta.metadata_confidence = 0.6;
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("native_codex".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));
        assert!(
            SessionApplication::new(state.clone())
                .transition_session_status(id, None, "ended")
                .await
        );
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        let snapshot = meta.ending_observed_status_snapshot.unwrap();
        assert_eq!(snapshot.source, "agent");
        assert_eq!(snapshot.confidence, Some(1.0));
        assert_eq!(snapshot.attention_origin.as_deref(), Some("native_codex"));
    }

    #[test]
    fn failed_topic_write_does_not_promote_the_live_label() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "failed-topic-write";
        let placeholder = crate::session_types::placeholder_label(id);
        let mut meta = crate::test_support::test_session_metadata(
            id,
            &placeholder,
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.label_source = metadata::LabelSource::Placeholder;
        let ws_guard = state.workspace.lock().unwrap();
        let store = &ws_guard.as_ref().unwrap().metadata;
        store.write_session(&meta);
        std::fs::create_dir(
            store
                .sessions_dir()
                .join(format!("{id}.json.write-blocked")),
        )
        .unwrap();
        drop(ws_guard);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.label = placeholder.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        assert!(
            !SessionApplication::new(state.clone()).record_user_input_topic(
                id,
                "A new topic",
                true,
                None
            )
        );
        assert_eq!(state.sessions.lock().unwrap()[id].info.label, placeholder);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            placeholder
        );
    }

    #[tokio::test]
    async fn transition_session_status_without_workspace_keeps_live_terminal_transition() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "status-transition-no-workspace";
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));
        *state.workspace.lock().unwrap() = None;

        assert!(
            SessionApplication::new(state.clone())
                .transition_session_status(id, None, "ended")
                .await
        );

        let sessions = state.sessions.lock().unwrap();
        let live = &sessions[id].info;
        assert_eq!(live.status, "running");
        assert_eq!(live.lifecycle_phase, "ending");
        assert_eq!(live.lifecycle, "stopping");
    }

    #[tokio::test]
    async fn invalid_lifecycle_intent_leaves_live_and_persisted_state_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "invalid-lifecycle-intent";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Status transition",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        let record = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.try_write_session(&metadata).unwrap();
            store.sessions_dir().join(format!("{id}.json"))
        };
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));
        let before = std::fs::read(&record).unwrap();
        let live = state.sessions.lock().unwrap()[id].info.clone();
        assert!(
            !SessionApplication::new(state.clone())
                .transition_session_status(id, None, "unrecognized")
                .await
        );
        assert_eq!(std::fs::read(&record).unwrap(), before);
        let after = &state.sessions.lock().unwrap()[id].info;
        assert_eq!(after.status, live.status);
        assert_eq!(after.lifecycle_phase, live.lifecycle_phase);
        assert_eq!(after.lifecycle, live.lifecycle);
    }

    #[tokio::test]
    async fn transition_session_status_application_updates_persisted_and_live_terminal_state() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "status-transition-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Status transition",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.observed_status = Some("blocked".into());
        metadata.metadata_source = "peon".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.lifecycle_phase = "active".into();
        handle.info.lifecycle = "alive".into();
        handle.info.observed_status = Some("blocked".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            SessionApplication::new(state.clone())
                .transition_session_status(id, None, "ended")
                .await
        );

        let live = state.sessions.lock().unwrap()[id].info.clone();
        assert_eq!(live.status, "running");
        assert_eq!(live.lifecycle_phase, "ending");
        assert_eq!(live.lifecycle, "stopping");
        assert_eq!(live.observed_status, None);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.lifecycle_phase, "ending");
        assert_eq!(stored.pending_terminal_status.as_deref(), Some("ended"));
        assert_eq!(
            stored
                .ending_observed_status_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.value.as_deref()),
            Some("blocked")
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_events(id)
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn delayed_terminal_transition_persists_metadata_after_runtime_fallback_marks_ending() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "fallback-ending-transition";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Fallback ending transition",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.observed_status = Some("working".into());
        metadata.metadata_source = "peon".into();
        metadata.metadata_confidence = 0.8;
        metadata.final_observed_status_snapshot = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut handle = attention_test_handle(id, root.path());
        let generation = handle.runtime.run_generation();
        handle.info.status = "running".into();
        handle.info.lifecycle_phase = "ending".into();
        handle.info.lifecycle = "stopping".into();
        handle.info.observed_status = None;
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            SessionApplication::new(state.clone())
                .transition_session_status(id, Some(generation), "ended")
                .await,
            "the delayed transition must persist metadata after the runtime fallback marks the live handle ending"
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
        assert_eq!(stored.lifecycle_phase, "ending");
        assert_eq!(stored.pending_terminal_status.as_deref(), Some("ended"));
        let ending_snapshot = stored.ending_observed_status_snapshot.unwrap();
        assert_eq!(ending_snapshot.value.as_deref(), Some("working"));
        assert_eq!(ending_snapshot.source, "peon");
        assert_eq!(ending_snapshot.confidence, Some(0.8));
    }

    #[tokio::test]
    async fn delayed_terminal_transition_cannot_regress_finalized_metadata() {
        // Finalization persists ended before updating the live handle. Cover
        // both sides of that gap while the original transition is delayed.
        for final_live_phase in ["ending", "ended"] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = "delayed-terminal-transition";
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                "Delayed transition",
                &root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            metadata.lifecycle_phase = "active".into();
            metadata.lifecycle = "alive".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
            let mut handle = attention_test_handle(id, root.path());
            handle.info.lifecycle_phase = "active".into();
            handle.info.lifecycle = "alive".into();
            state.sessions.lock().unwrap().insert(id.into(), handle);

            let workspace_guard = state.workspace.lock().unwrap();
            let transition = tokio::spawn({
                let state = state.clone();
                async move {
                    SessionApplication::new(state)
                        .transition_session_status(id, None, "ended")
                        .await
                }
            });
            tokio::time::timeout(std::time::Duration::from_secs(1), async {
                loop {
                    if state.sessions.lock().unwrap()[id].info.lifecycle_phase == "ending" {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("terminal transition should enter ending before waiting on metadata");

            let ws = workspace_guard.as_ref().unwrap();
            let mut finalized = ws.metadata.read_session(id).unwrap();
            finalized.status = "ended".into();
            finalized.lifecycle_phase = "ended".into();
            finalized.lifecycle = "dead".into();
            finalized.pending_terminal_status = None;
            ws.metadata.write_session(&finalized);
            let mut sessions_guard = state.sessions.lock().unwrap();
            sessions_guard.get_mut(id).unwrap().info.lifecycle_phase = final_live_phase.into();
            drop(workspace_guard);

            // Keep the live state locked long enough for the detached transition to
            // encounter WouldBlock. It must release the workspace lock and retry,
            // rather than treating temporary contention as a missing live handle.
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            let stored_while_sessions_locked = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(stored_while_sessions_locked.lifecycle_phase, "ended");
            drop(sessions_guard);

            assert!(
                !tokio::time::timeout(std::time::Duration::from_secs(1), transition)
                    .await
                    .expect(
                        "detached transition should finish after the workspace lock is released"
                    )
                    .unwrap()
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
            assert_eq!(stored.lifecycle_phase, "ended");
            assert_eq!(stored.status, "ended");
        }
    }

    #[tokio::test]
    async fn delayed_nonterminal_transition_cannot_regress_ending_handle() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "delayed-nonterminal-transition";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Delayed transition",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.lifecycle_phase = "active".into();
        handle.info.lifecycle = "alive".into();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let workspace_guard = state.workspace.lock().unwrap();
        let transition = tokio::spawn({
            let state = state.clone();
            async move {
                SessionApplication::new(state)
                    .transition_session_status(id, None, "creating")
                    .await
            }
        });
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                if state.sessions.lock().unwrap()[id].info.lifecycle_phase == "creating" {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("nonterminal transition should update the live handle before waiting on metadata");

        let ws = workspace_guard.as_ref().unwrap();
        let mut ending = ws.metadata.read_session(id).unwrap();
        ending.status = "running".into();
        ending.lifecycle_phase = "ending".into();
        ending.lifecycle = "stopping".into();
        ending.pending_terminal_status = Some("ended".into());
        ws.metadata.write_session(&ending);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let info = &mut sessions.get_mut(id).unwrap().info;
            info.status = "running".into();
            info.lifecycle_phase = "ending".into();
            info.lifecycle = "stopping".into();
        }
        drop(workspace_guard);

        assert!(
            !tokio::time::timeout(std::time::Duration::from_secs(1), transition)
                .await
                .expect("delayed transition should finish after the workspace lock is released")
                .unwrap()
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
        assert_eq!(stored.lifecycle_phase, "ending");
        assert_eq!(stored.pending_terminal_status.as_deref(), Some("ended"));
    }

    #[test]
    fn reset_session_topic_preserves_codex_grants_and_updates_other_native_blocks() {
        for (harness_id, native_id, keeps_previous, blocks_current) in [
            ("codex", Some("current-native"), true, false),
            ("claude-code", Some("current-native"), false, true),
            ("copilot", None, false, false),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = format!("reset-native-block-{harness_id}");
            let mut meta = crate::test_support::test_session_metadata(
                &id,
                "Old topic",
                root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = harness_id.into();
            meta.resume = native_id.map(|native_id| harness::ResumeMemory {
                state: harness::ResumeState::Available,
                preferred_strategy: harness::ResumeStrategy::Exact,
                harness_session_id: Some(native_id.into()),
                latest_fallback: false,
                last_seen_at: None,
            });
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
            crate::codex_session_store::block_native_label_refresh(&id, "previous-native");

            assert!(SessionApplication::new(state).reset_session_topic(&id, None));
            assert_eq!(
                crate::codex_session_store::native_label_refresh_is_blocked(&id, "previous-native"),
                keeps_previous,
                "{harness_id}: previous block",
            );
            assert_eq!(
                crate::codex_session_store::native_label_refresh_is_blocked(&id, "current-native"),
                blocks_current,
                "{harness_id}: current block",
            );
            crate::codex_session_store::clear_native_label_refresh_block(&id);
        }
    }

    #[test]
    fn reset_session_topic_clears_queued_label_work_and_resets_both_copies() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "reset-topic-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Old topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.label = "Old topic".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.label = "Old topic".into();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 4);
        state.peon.label_hint.write().unwrap().insert(
            id.into(),
            crate::LabelHint {
                text: "stale topic".into(),
                epoch: 4,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.into());

        assert!(SessionApplication::new(state.clone()).reset_session_topic(id, None));

        let placeholder = crate::session_types::placeholder_label(id);
        assert_eq!(state.sessions.lock().unwrap()[id].info.label, placeholder);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            placeholder
        );
        assert_eq!(state.peon.label_epochs.read().unwrap().get(id), Some(&5));
        assert!(state.peon.label_hint.read().unwrap().get(id).is_none());
        assert!(!state.peon.label_pending.read().unwrap().contains(id));
    }

    #[test]
    fn reset_session_topic_persists_without_live_handle_and_resets_live_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let metadata_only_id = "reset-topic-metadata-only";
        let mut metadata = crate::test_support::test_session_metadata(
            metadata_only_id,
            "Old metadata topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.label = "Old metadata topic".into();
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
            .insert(metadata_only_id.into(), 2);
        assert!(SessionApplication::new(state.clone()).reset_session_topic(metadata_only_id, None));
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(metadata_only_id)
                .unwrap()
                .label,
            crate::session_types::placeholder_label(metadata_only_id)
        );

        let live_only_id = "reset-topic-live-only";
        let mut handle = attention_test_handle(live_only_id, root.path());
        handle.info.label = "Old live topic".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(live_only_id.into(), handle);
        *state.workspace.lock().unwrap() = None;
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(live_only_id.into(), 7);
        crate::codex_session_store::block_native_label_refresh(live_only_id, "retained-native");
        assert!(SessionApplication::new(state.clone()).reset_session_topic(live_only_id, None));
        assert!(crate::codex_session_store::native_label_refresh_is_blocked(
            live_only_id,
            "retained-native",
        ));
        crate::codex_session_store::clear_native_label_refresh_block(live_only_id);
        assert_eq!(
            state.sessions.lock().unwrap()[live_only_id].info.label,
            crate::session_types::placeholder_label(live_only_id)
        );
        assert_eq!(
            state.peon.label_epochs.read().unwrap().get(live_only_id),
            Some(&8)
        );
    }

    #[test]
    fn clear_forgotten_session_tracking_removes_all_label_side_tables() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "clear-forgotten-application";
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 4);
        state.peon.label_hint.write().unwrap().insert(
            id.into(),
            crate::LabelHint {
                text: "stale topic".into(),
                epoch: 4,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.into());

        SessionApplication::new(state.clone()).clear_forgotten_session_tracking(id);

        assert!(!state.peon.label_epochs.read().unwrap().contains_key(id));
        assert!(!state.peon.label_hint.read().unwrap().contains_key(id));
        assert!(!state.peon.label_pending.read().unwrap().contains(id));
    }

    #[test]
    fn clear_forgotten_session_tracking_ignores_missing_ids() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());

        SessionApplication::new(state.clone()).clear_forgotten_session_tracking("missing");

        assert!(state.peon.label_epochs.read().unwrap().is_empty());
        assert!(state.peon.label_hint.read().unwrap().is_empty());
        assert!(state.peon.label_pending.read().unwrap().is_empty());
    }

    #[test]
    fn clear_ended_session_tracking_removes_runtime_state_but_preserves_label_work() {
        let _lease_guard = crate::runtime::peon_runtime::diagnostic_test_guard();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "clear-ended-application";
        let token = "ended-session-report-token";

        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(id.into(), tokio::time::Instant::now());
        state
            .peon
            .last_inference
            .write()
            .unwrap()
            .insert(id.into(), "working".into());
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(id.into(), "pending input".into());
        state
            .peon
            .reported_cwd
            .write()
            .unwrap()
            .insert(id.into(), "/tmp/ended-session".into());
        state.session_pids.lock().unwrap().insert(id.into(), 4242);
        crate::runtime::terminal_runtime::set_workflow_report_token(id, token.into());

        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 7);
        state.peon.label_hint.write().unwrap().insert(
            id.into(),
            crate::LabelHint {
                text: "queued topic".into(),
                epoch: 7,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state.peon.label_pending.write().unwrap().insert(id.into());

        SessionApplication::new(state.clone()).clear_ended_session_tracking(id);

        assert!(!state.peon.last_output.read().unwrap().contains_key(id));
        assert!(!state.peon.last_inference.read().unwrap().contains_key(id));
        assert!(!state.peon.input_buf.read().unwrap().contains_key(id));
        assert!(!state.peon.reported_cwd.read().unwrap().contains_key(id));
        assert!(!state.session_pids.lock().unwrap().contains_key(id));
        assert!(!crate::runtime::terminal_runtime::verify_workflow_report_token(id, token));
        assert_eq!(state.peon.label_epochs.read().unwrap().get(id), Some(&7));
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(id),
            Some(&crate::LabelHint {
                text: "queued topic".into(),
                epoch: 7,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );
        assert!(state.peon.label_pending.read().unwrap().contains(id));
    }

    #[test]
    fn persist_input_label_updates_durable_and_live_copies() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-input-label-both";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Old topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let handle = attention_test_handle(id, root.path());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 4);

        assert!(
            SessionApplication::new(state.clone()).persist_input_label_for_test(
                id,
                "New topic".into(),
                4
            )
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            "New topic"
        );
        assert_eq!(state.sessions.lock().unwrap()[id].info.label, "New topic");
    }

    #[test]
    fn persist_codex_label_requires_exact_live_identity_and_automatic_source() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-codex-label";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Placeholder",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "codex".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.label_source = metadata::LabelSource::Peon;
        metadata.resume = Some(crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: Some("thread-42".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("codex".into());
        let runtime_identity = handle.runtime.identity();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            SessionApplication::new(state.clone()).persist_codex_label_for_runtime(
                id,
                "thread-42",
                "Saved Codex name".into(),
                &runtime_identity,
                0,
                None,
            )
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
        assert_eq!(stored.label, "Saved Codex name");
        assert_eq!(stored.label_source, metadata::LabelSource::Codex);
        let revision = || {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .try_read_revisioned_session(id)
                .unwrap()
                .unwrap()
                .revision
        };
        let before = revision();
        assert!(
            SessionApplication::new(state.clone()).persist_codex_label_for_runtime(
                id,
                "thread-42",
                "Saved Codex name".into(),
                &runtime_identity,
                0,
                None,
            )
        );
        assert_eq!(
            revision(),
            before,
            "unchanged native titles must not rewrite metadata"
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.label,
            "Saved Codex name"
        );

        let wrong_identity = crate::runtime::session_runtime::RuntimeIdentity {
            runtime_instance_id: "stale-runtime".into(),
            run_generation: runtime_identity.run_generation,
        };
        assert!(
            !SessionApplication::new(state.clone()).persist_codex_label_for_runtime(
                id,
                "thread-42",
                "Stale name".into(),
                &wrong_identity,
                0,
                None,
            )
        );
        crate::codex_session_store::invalidate_label_refresh_generation(id);
        assert!(
            !SessionApplication::new(state).persist_codex_label_for_runtime(
                id,
                "thread-42",
                "Reset-stale name".into(),
                &runtime_identity,
                0,
                None,
            )
        );
    }

    #[test]
    fn persist_codex_label_does_not_replace_user_source() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-codex-user-label";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "User label",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "codex".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.label_source = metadata::LabelSource::User;
        metadata.resume = Some(crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: Some("thread-43".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("codex".into());
        let runtime_identity = handle.runtime.identity();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            !SessionApplication::new(state.clone()).persist_codex_label_for_runtime(
                id,
                "thread-43",
                "Native name".into(),
                &runtime_identity,
                0,
                None,
            )
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            "User label"
        );
    }

    #[test]
    fn persist_input_label_updates_live_copy_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-input-label-live-only";
        let handle = attention_test_handle(id, root.path());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        *state.workspace.lock().unwrap() = None;
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 2);

        assert!(
            SessionApplication::new(state.clone()).persist_input_label_for_test(
                id,
                "Live topic".into(),
                2
            )
        );
        assert_eq!(state.sessions.lock().unwrap()[id].info.label, "Live topic");
    }

    #[test]
    fn persist_input_label_updates_durable_copy_without_live_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-input-label-metadata-only";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Old topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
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
            .insert(id.into(), 7);

        assert!(
            SessionApplication::new(state.clone()).persist_input_label_for_test(
                id,
                "Metadata topic".into(),
                7
            )
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            "Metadata topic"
        );
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[test]
    fn persist_input_label_ignores_stale_epoch() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-input-label-stale";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Old topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.label = "Live old topic".into();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 5);

        assert!(
            !SessionApplication::new(state.clone()).persist_input_label_for_test(
                id,
                "Stale topic".into(),
                4
            )
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .label,
            "Old topic"
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.label,
            "Live old topic"
        );
    }

    #[test]
    fn persist_input_label_is_noop_without_workspace_or_live_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "persist-input-label-noop";
        *state.workspace.lock().unwrap() = None;
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(id.into(), 3);

        assert!(
            !SessionApplication::new(state.clone()).persist_input_label_for_test(
                id,
                "Unused topic".into(),
                3
            )
        );
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[test]
    fn record_user_input_topic_persists_metadata_only_and_does_not_queue_without_seed() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "input-topic-metadata-only";
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Existing topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let queued = SessionApplication::new(state.clone()).record_user_input_topic(
            id,
            "follow up",
            false,
            None,
        );

        assert!(!queued);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.last_user_input.as_deref(), Some("follow up"));
        assert_eq!(stored.label, "Existing topic");
        assert!(state.sessions.lock().unwrap().get(id).is_none());
    }

    #[test]
    fn record_user_input_topic_seeds_placeholder_and_mirrors_live_label_once() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "input-topic-seed";
        let placeholder = crate::session_types::placeholder_label(id);
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            &placeholder,
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.label = placeholder.clone();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.label = placeholder;
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            SessionApplication::new(state.clone()).record_user_input_topic(
                id,
                "add retry logic",
                true,
                None
            )
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.label,
            "add retry logic"
        );
        assert!(
            !SessionApplication::new(state.clone()).record_user_input_topic(
                id,
                "replace topic",
                true,
                None
            )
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
        assert_eq!(stored.label, "add retry logic");
        assert_eq!(stored.last_user_input.as_deref(), Some("replace topic"));
    }

    #[test]
    fn record_user_input_topic_clears_summary_without_queueing_label_refinement() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "input-topic-summary-only";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Existing topic",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.label_source = metadata::LabelSource::TerminalInput;
        meta.summary = Some("Prior activity".into());
        meta.provenance.summary_source = Some("peon".into());
        meta.provenance.summary_confidence = Some(0.8);
        meta.provenance.summary_observed_at = Some("2026-12-05T00:00:00Z".into());
        let position = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&meta);
            store.capture_summary_write_position(id).unwrap().unwrap()
        };
        let mut handle = attention_test_handle(id, root.path());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.label = meta.label.clone();
        crate::runtime::observed_status::mirror_current_summary(&mut handle.info, &meta);
        state.sessions.lock().unwrap().insert(id.into(), handle);

        assert!(
            !SessionApplication::new(state.clone()).record_user_input_topic(
                id,
                "follow up",
                true,
                Some(&position)
            )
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
        assert_eq!(stored.last_user_input.as_deref(), Some("follow up"));
        assert_eq!(stored.label, "Existing topic");
        assert!(stored.summary.is_none());
        assert!(stored.provenance.summary_source.is_none());
        assert!(stored.provenance.summary_confidence.is_none());
        assert!(stored.provenance.summary_observed_at.is_none());
        let sessions = state.sessions.lock().unwrap();
        let info = &sessions[id].info;
        assert_eq!(info.label, "Existing topic");
        assert!(info.summary.is_none());
        assert!(info.provenance.summary_source.is_none());
        assert!(info.provenance.summary_confidence.is_none());
        assert!(info.provenance.summary_observed_at.is_none());
    }

    #[test]
    fn record_user_input_topic_seed_without_live_handle_still_requests_refinement() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "input-topic-offline-seed";
        let placeholder = crate::session_types::placeholder_label(id);
        let mut meta = crate::test_support::test_session_metadata(
            id,
            &placeholder,
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.label_source = metadata::LabelSource::Placeholder;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        assert!(
            SessionApplication::new(state.clone()).record_user_input_topic(
                id,
                "describe work",
                true,
                None
            )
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
        assert_eq!(stored.label, "describe work");
        assert_eq!(stored.last_user_input.as_deref(), Some("describe work"));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[test]
    fn record_user_input_topic_missing_state_is_safe_noop() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());

        assert!(!SessionApplication::new(state).record_user_input_topic(
            "missing-input-topic",
            "describe work",
            true,
            None
        ));
    }

    #[test]
    fn refresh_workflow_recommendations_is_a_noop_without_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;

        SessionApplication::new(state).refresh_workflow_recommendations();
    }

    #[test]
    fn refresh_workflow_recommendations_persists_evaluated_proposals() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for (key, evidence) in [("first", "first failure"), ("second", "second failure")] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "workflow-refresh-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: evidence.into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }

        SessionApplication::new(state.clone()).refresh_workflow_recommendations();

        let workspace = state.workspace.lock().unwrap();
        let proposals = workspace
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        assert_eq!(proposals.len(), 1);
        assert_eq!(
            proposals[0].source_session_ids,
            vec!["workflow-refresh-session"]
        );
    }

    #[test]
    fn refresh_workflow_recommendations_is_a_noop_when_proposals_are_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for (key, evidence) in [("first", "first failure"), ("second", "second failure")] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "workflow-noop-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: evidence.into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }

        let application = SessionApplication::new(state.clone());
        application.refresh_workflow_recommendations();

        let (initial, rec_path, aged_mtime) = {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            let proposals = workspace.recommendation_store.list().unwrap();
            assert_eq!(proposals.len(), 1);
            let rec_dir = workspace.metadata.root_path().join("recommendations");
            let rec_path = std::fs::read_dir(&rec_dir)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
                .expect("recommendation json file");
            let aged_mtime = std::time::SystemTime::now() - std::time::Duration::from_secs(15);
            std::fs::OpenOptions::new()
                .write(true)
                .open(&rec_path)
                .unwrap()
                .set_modified(aged_mtime)
                .unwrap();
            let recorded_mtime = std::fs::metadata(&rec_path).unwrap().modified().unwrap();
            (proposals[0].clone(), rec_path, recorded_mtime)
        };

        application.refresh_workflow_recommendations();

        let workspace = state.workspace.lock().unwrap();
        let after = workspace
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].updated_at, initial.updated_at);
        let after_mtime = std::fs::metadata(&rec_path).unwrap().modified().unwrap();
        assert_eq!(
            after_mtime, aged_mtime,
            "unchanged recommendation refresh must not rewrite the recommendation file"
        );
    }

    #[test]
    fn refresh_workflow_recommendations_refreshes_derived_active_rollup_parent() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for (problem_area, prefix) in [("network", "network"), ("storage", "storage")] {
                for index in 0..5 {
                    let key = format!("{prefix}-{index}");
                    let session_id =
                        format!("workflow-rollup-refresh-session-{problem_area}-{index}");
                    workspace
                        .workflow_observations
                        .record_observation(
                            &session_id,
                            crate::workflow_observations::ObservationOrigin::Peon,
                            &key,
                            crate::workflow_observations::ObservationCandidate {
                                kind: crate::workflow_observations::ObservationKind::Obstacle,
                                description: "The setup blocks progress".into(),
                                evidence: format!("The {problem_area} setup failed again"),
                                problem_area: Some(problem_area.into()),
                                reported_impact: crate::workflow_observations::Impact::Medium,
                                confidence: Some(0.8),
                            },
                        )
                        .unwrap();
                }
            }
        }
        application.refresh_workflow_recommendations();
        let mut members = application.list_recommendations().unwrap().0;
        assert_eq!(members.len(), 2);
        members.sort_by(|a, b| a.id.cmp(&b.id));
        let member_ids = members.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let parent_id = crate::taskmaster::stable_rollup_id(&member_ids);
        let mut parent = members[0].clone();
        parent.id = parent_id.clone();
        parent.chain_id = parent_id.clone();
        parent.dedupe_key = format!("rollup:v1:{parent_id}");
        parent.title = "Combined setup problems".into();
        parent.summary = "Keep the setup reliable".into();
        parent.rollup_member_ids = member_ids.clone();
        parent.rollup_member_dedupe_keys = members.iter().map(|m| m.dedupe_key.clone()).collect();
        parent.rollup_member_dedupe_keys.sort();
        parent.rollup_generation = Some(1);
        parent.rolled_up_by = None;
        refresh_rollup_parent_projection(&mut parent, &members, "2026-10-01T00:00:00Z");
        for member in &mut members {
            member.status = RecommendationStatus::RolledUp;
            member.rolled_up_by = Some(parent_id.clone());
        }
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().recommendation_store;
            let (_, existing_hashes) = store.list_with_hashes().unwrap();
            let mut expected = BTreeMap::new();
            expected.insert(parent_id.clone(), None);
            for member in &members {
                expected.insert(member.id.clone(), existing_hashes.get(&member.id).cloned());
            }
            let mut graph = members;
            graph.push(parent);
            store
                .apply_recommendation_graph_transaction(&expected, &graph)
                .unwrap();
        }
        let before = application.get_recommendation(&parent_id).unwrap().unwrap();
        assert_eq!(before.workflow_improvement.recurrence_count, 10);
        assert_eq!(before.source_session_ids.len(), 10);
        assert_eq!(
            before.workflow_improvement.affected_session_ids,
            before.source_session_ids
        );

        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .workflow_observations
                .record_observation(
                    "workflow-rollup-refresh-session-network-new",
                    crate::workflow_observations::ObservationOrigin::Peon,
                    "network-third",
                    crate::workflow_observations::ObservationCandidate {
                        kind: crate::workflow_observations::ObservationKind::Obstacle,
                        description: "The setup blocks progress".into(),
                        evidence: "The network setup failed a third time".into(),
                        problem_area: Some("network".into()),
                        reported_impact: crate::workflow_observations::Impact::Medium,
                        confidence: Some(0.8),
                    },
                )
                .unwrap();
        }
        application.refresh_workflow_recommendations();

        let after = application.get_recommendation(&parent_id).unwrap().unwrap();
        assert_eq!(after.workflow_improvement.recurrence_count, 11);
        assert_eq!(after.evidence.len(), 11);
        assert_eq!(after.source_session_ids.len(), 11);
        assert!(after
            .workflow_improvement
            .observation_ids
            .iter()
            .any(|id| !before.workflow_improvement.observation_ids.contains(id)));
    }

    /// Seeds one proposed ImproveWorkflow recommendation directly through the
    /// store: empty (under-eligible) or two qualifying citations (healthy).
    fn seed_audit_card(
        state: &Arc<AppState>,
        id: &str,
        dedupe_key_suffix: &str,
        created_at: &str,
        healthy: bool,
    ) -> Recommendation {
        let evidence = if healthy {
            vec![
                crate::taskmaster::WorkflowObservationEvidence {
                    observation_id: format!("{id}-one"),
                    sequence: 1,
                    session_id: "audit-session".into(),
                    kind: crate::workflow_observations::ObservationKind::Obstacle,
                    description: "The setup blocks progress".into(),
                    evidence: "first failure".into(),
                    problem_area: Some("build".into()),
                    reported_impact: crate::workflow_observations::Impact::Medium,
                    source: crate::workflow_observations::ObservationSource::Agent,
                    confidence: 0.8,
                    observed_at: (chrono::Utc::now() - chrono::Duration::days(2))
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                },
                crate::taskmaster::WorkflowObservationEvidence {
                    observation_id: format!("{id}-two"),
                    sequence: 2,
                    session_id: "audit-session".into(),
                    kind: crate::workflow_observations::ObservationKind::Obstacle,
                    description: "The setup blocks progress".into(),
                    evidence: "second failure".into(),
                    problem_area: Some("build".into()),
                    reported_impact: crate::workflow_observations::Impact::Medium,
                    source: crate::workflow_observations::ObservationSource::Peon,
                    confidence: 0.8,
                    observed_at: (chrono::Utc::now() - chrono::Duration::days(1))
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                },
            ]
        } else {
            Vec::new()
        };
        let card = Recommendation {
            assessment: None,
            id: id.into(),
            workspace_id: state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .path
                .display()
                .to_string(),
            chain_id: dedupe_key_suffix.into(),
            chain_depth: 0,
            recommendation_type: RecommendationType::ImproveWorkflow,
            status: RecommendationStatus::Proposed,
            priority: crate::workflow_observations::Impact::Medium,
            title: format!("Card {id}"),
            summary: "Fix the thing".into(),
            reason: vec!["audit seed".into()],
            evidence,
            repository_evidence: Vec::new(),
            knowledge_evidence: Vec::new(),
            source_session_ids: vec!["audit-session".into()],
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: None,
            confidence: crate::taskmaster::RecommendationConfidence::Medium,
            requires_approval: false,
            dedupe_key: format!("improve_workflow:v1:tooling:audit-{dedupe_key_suffix}"),
            created_at: created_at.into(),
            updated_at: created_at.into(),
            expires_at: None,
            workflow_improvement: crate::taskmaster::WorkflowImprovement {
                proposed_improvement: "Fix the thing".into(),
                target_surface: crate::taskmaster::TargetSurface::Tooling,
                observation_ids: Vec::new(),
                recurrence_count: 2,
                affected_session_ids: vec!["audit-session".into()],
                impact: crate::workflow_observations::Impact::Medium,
                expected_benefit: "Fewer blockers".into(),
                supersedes_recommendation_id: None,
                dismissal_watermark: None,
            },
            completion_packet: None,
            audit: None,
            rollup_member_ids: Vec::new(),
            rollup_member_dedupe_keys: Vec::new(),
            rollup_generation: None,
            rolled_up_by: None,
            proposed_change: None,
            brain_analysis: None,
        };
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();
        card
    }

    fn seed_cleanup_card_for_entries(
        state: &Arc<AppState>,
        id: &str,
        status: RecommendationStatus,
        entries: Vec<crate::taskmaster::AuditCleanupEntry>,
    ) -> Recommendation {
        let mut card =
            crate::test_support::test_recommendation_with_evidence_ids(id, Vec::new(), status);
        card.recommendation_type = RecommendationType::Cleanup;
        card.workspace_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .path
            .display()
            .to_string();
        card.chain_id = "cleanup:v1".into();
        card.dedupe_key = "cleanup:v1".into();
        card.requires_approval = true;
        card.audit = Some(crate::taskmaster::AuditCleanup {
            scanned: entries.len(),
            healthy: 0,
            stale_after_days: 14,
            entries,
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();
        card
    }

    #[test]
    fn accept_cleanup_recommendation_dismisses_flagged_skips_drift_and_completes_the_card() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let flagged_a = seed_audit_card(
            &state,
            "batch-flagged-a",
            "flagged-a",
            "2026-10-01T00:00:00Z",
            false,
        );
        let flagged_b = seed_audit_card(
            &state,
            "batch-flagged-b",
            "flagged-b",
            "2026-10-02T00:00:00Z",
            false,
        );
        let healthy = seed_audit_card(
            &state,
            "batch-healthy",
            "healthy",
            "2026-10-03T00:00:00Z",
            true,
        );

        let mut card = crate::test_support::test_recommendation_with_evidence_ids(
            "batch-cleanup-card",
            Vec::new(),
            RecommendationStatus::Proposed,
        );
        card.recommendation_type = RecommendationType::Cleanup;
        card.workspace_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .path
            .display()
            .to_string();
        card.chain_id = "cleanup:v1".into();
        card.dedupe_key = "cleanup:v1".into();
        card.requires_approval = true;
        card.audit = Some(crate::taskmaster::AuditCleanup {
            entries: vec![
                crate::taskmaster::AuditCleanupEntry {
                    id: flagged_a.id.clone(),
                    title: flagged_a.title.clone(),
                    criteria: vec![crate::taskmaster::AuditCriterion::UnderEligible],
                },
                crate::taskmaster::AuditCleanupEntry {
                    id: flagged_b.id.clone(),
                    title: flagged_b.title.clone(),
                    criteria: vec![crate::taskmaster::AuditCriterion::Stale],
                },
            ],
            scanned: 2,
            healthy: 1,
            stale_after_days: 14,
        });
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .recommendation_store
                .put(&card.clone())
                .unwrap();
            workspace
                .as_ref()
                .unwrap()
                .recommendation_store
                .dismiss(&flagged_b.id, "2026-10-04T00:00:00Z".into(), None)
                .unwrap();
        }

        let (completed, skipped) = application
            .accept_cleanup_recommendation(&card.id)
            .unwrap()
            .unwrap();
        assert_eq!(completed.status, RecommendationStatus::Completed);
        assert_eq!(
            skipped,
            vec![crate::session_application::SkippedEntry {
                id: flagged_b.id.clone(),
                status: RecommendationStatus::Dismissed,
            }]
        );

        let remaining = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        let by_id = |id: &str| remaining.iter().find(|r| r.id == id).unwrap();
        let persisted_flagged_a = by_id(flagged_a.id.as_str());
        assert_eq!(persisted_flagged_a.status, RecommendationStatus::Dismissed);
        assert_eq!(
            persisted_flagged_a
                .workflow_improvement
                .dismissal_watermark
                .as_ref()
                .unwrap()
                .reason
                .as_deref(),
            Some("audit:under_eligible@batch-cleanup-card")
        );
        assert_eq!(
            by_id(healthy.id.as_str()).status,
            RecommendationStatus::Proposed
        );
        let persisted_card = by_id(card.id.as_str());
        assert_eq!(persisted_card.status, RecommendationStatus::Completed);
        assert_eq!(
            persisted_card.workflow_improvement.dismissal_watermark,
            None
        );
    }

    #[test]
    fn accept_cleanup_recommendation_rejects_a_completed_card() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let flagged = seed_audit_card(
            &state,
            "batch-flagged",
            "flagged",
            "2026-10-01T00:00:00Z",
            false,
        );
        let card = seed_cleanup_card_for_entries(
            &state,
            "completed-cleanup-card",
            RecommendationStatus::Completed,
            vec![crate::taskmaster::AuditCleanupEntry {
                id: flagged.id,
                title: flagged.title,
                criteria: vec![crate::taskmaster::AuditCriterion::UnderEligible],
            }],
        );
        assert!(matches!(
            application.accept_cleanup_recommendation(&card.id).err(),
            Some(crate::taskmaster::store::StoreError::InvalidTransition)
        ));
    }

    #[test]
    fn accept_cleanup_recommendation_aborts_atomically_when_persistence_fails() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let flagged = seed_audit_card(
            &state,
            "fault-flagged",
            "fault-flagged",
            "2026-10-01T00:00:00Z",
            false,
        );
        let card = seed_cleanup_card_for_entries(
            &state,
            "fault-cleanup-card",
            RecommendationStatus::Proposed,
            vec![crate::taskmaster::AuditCleanupEntry {
                id: flagged.id,
                title: flagged.title,
                criteria: vec![crate::taskmaster::AuditCriterion::UnderEligible],
            }],
        );

        crate::taskmaster::store::set_fault_point(Some(
            crate::taskmaster::store::FaultPoint::ManifestCommit,
        ));
        let result = application.accept_cleanup_recommendation(&card.id);
        crate::taskmaster::store::set_fault_point(None);
        assert!(result.is_err());

        let remaining = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        assert!(remaining
            .iter()
            .any(|r| r.id == card.id && r.status == RecommendationStatus::Proposed));
        assert!(remaining
            .iter()
            .any(|r| r.id == "fault-flagged" && r.status == RecommendationStatus::Proposed));
    }

    #[test]
    fn dismiss_recommendation_persists_the_transition_under_the_application() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for key in ["first", "second"] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "workflow-dismiss-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }

        let application = SessionApplication::new(state.clone());
        application.refresh_workflow_recommendations();
        let recommendation_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap()
            .pop()
            .unwrap()
            .id;
        let dismissed = application
            .dismiss_recommendation(&recommendation_id)
            .unwrap()
            .unwrap();

        assert_eq!(
            dismissed.status,
            crate::taskmaster::RecommendationStatus::Dismissed
        );
        let reloaded = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&recommendation_id)
            .unwrap()
            .unwrap();
        assert_eq!(
            reloaded.status,
            crate::taskmaster::RecommendationStatus::Dismissed
        );
        assert!(reloaded.workflow_improvement.dismissal_watermark.is_some());
    }

    #[test]
    fn dismiss_recommendation_discards_a_proposed_cleanup_card() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        let mut card = crate::test_support::test_recommendation_with_evidence_ids(
            "cleanup-dismiss-card",
            Vec::new(),
            RecommendationStatus::Proposed,
        );
        card.recommendation_type = RecommendationType::Cleanup;
        card.chain_id = "cleanup:v1".into();
        card.dedupe_key = "cleanup:v1".into();
        card.requires_approval = true;
        card.workspace_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .path
            .display()
            .to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();

        let dismissed = application
            .dismiss_recommendation(&card.id)
            .unwrap()
            .unwrap();
        assert_eq!(dismissed.status, RecommendationStatus::Dismissed);
        assert!(dismissed.workflow_improvement.dismissal_watermark.is_some());

        let reloaded = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&card.id)
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.status, RecommendationStatus::Dismissed);
    }

    #[test]
    fn dismiss_recommendation_can_recover_a_stuck_execution() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "stuck-execution");
        let workspace = state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .unwrap()
            .recommendation_store
            .begin_execution(
                &recommendation_id,
                "active-session".into(),
                "2026-09-24T10:07:00Z".into(),
            )
            .unwrap();
        drop(workspace);

        let delivery_guard = RecommendationDeliveryGuard::new(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .path
                .as_path(),
            &recommendation_id,
        );
        assert!(recommendation_deliveries_in_flight_for_workspace(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .path
                .as_path()
        )
        .contains(&recommendation_id));
        assert!(matches!(
            SessionApplication::new(state.clone()).dismiss_recommendation(&recommendation_id),
            Err(RecommendationDismissError::Conflict)
        ));
        drop(delivery_guard);

        let dismissed = SessionApplication::new(state)
            .dismiss_recommendation(&recommendation_id)
            .unwrap()
            .unwrap();

        assert_eq!(dismissed.status, RecommendationStatus::Dismissed);
    }

    fn proposed_recommendation_id(state: &Arc<AppState>, key_prefix: &str) -> String {
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for key in [
                format!("{key_prefix}-first"),
                format!("{key_prefix}-second"),
            ] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "workflow-accept-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        &key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        SessionApplication::new(state.clone()).refresh_workflow_recommendations();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap()
            .pop()
            .unwrap()
            .id
    }

    fn write_alive_session(state: &Arc<AppState>, root: &std::path::Path, id: &str) {
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Active session",
            &root.display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
    }

    #[cfg(unix)]
    async fn start_pty_delivery_fixture(
        state: &Arc<AppState>,
        root: &std::path::Path,
        id: &str,
        body: &str,
    ) -> tokio::sync::broadcast::Receiver<crate::runtime::session_runtime::RuntimeEvent> {
        use crate::runtime::session_runtime::{start_session_runtime, SessionRuntime};
        write_alive_session(state, root, id);
        let mut handle = attention_test_handle(id, root);
        handle.info.harness = Some("shell".into());
        handle.info.harness_id = Some("shell".into());
        let (runtime, control_rx) = SessionRuntime::live(24, 80);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        handle.runtime = runtime;
        handle.kill_tx = kill_tx;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        // SIGALRM bounds the fixture child's lifetime even when output stalls.
        // Native writer cancellation remains platform-dependent (ADR 0075).
        let script = format!(
            "import os, signal, tty, time\n\
             signal.alarm(8)\n\
             tty.setraw(0)\n\
             os.write(1, b'pty-ready\\n')\n{body}"
        );
        start_session_runtime(
            state.clone(),
            crate::runtime::session_runtime::SessionRuntimeLaunch {
                id: id.into(),
                command: harness::CommandSpec {
                    program: "/usr/bin/python3".into(),
                    args: vec!["-u".into(), "-c".into(), script],
                    cwd: root.display().to_string(),
                },
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: portable_pty::PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();
        wait_for_pty_delivery_output(&mut events, "pty-ready").await;
        events
    }

    #[cfg(unix)]
    async fn wait_for_pty_delivery_output(
        events: &mut tokio::sync::broadcast::Receiver<
            crate::runtime::session_runtime::RuntimeEvent,
        >,
        marker: &str,
    ) {
        use crate::runtime::session_runtime::RuntimeEvent;
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk).contains(marker) =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("PTY output ended before {marker}: {error}"),
                }
            }
        })
        .await
        .expect("PTY output must progress while input is backpressured");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pty_delivery_drains_output_while_writing_large_input() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "pty-pressure";
        let mut events = start_pty_delivery_fixture(
            &state,
            root.path(),
            id,
            "os.read(0, 1)\n\
             data = b'z' * (1024 * 1024)\n\
             while data:\n    data = data[os.write(1, data):]\n\
             remaining = 256 * 1024\n\
             while remaining:\n    remaining -= len(os.read(0, min(remaining, 4096)))\n\
             os.write(1, b'pressure-delivered\\n')\ntime.sleep(6)\n",
        )
        .await;
        let input_state = state.clone();
        let request = tokio::spawn(async move {
            crate::runtime::session_runtime::send_runtime_input(
                &input_state,
                id,
                "x".repeat(256 * 1024 + 1),
            )
            .await
        });
        wait_for_pty_delivery_output(&mut events, "pressure-delivered").await;
        assert!(request.await.unwrap().is_ok());
        SessionApplication::new(state)
            .delete_session(id)
            .await
            .unwrap();
    }

    // Linux can retain a blocked native write after the last slave closes.
    // Stop still completes, but that unresolved write must keep its reservation
    // (ADR 0075). macOS returns a verified failed acknowledgement on this path.
    #[cfg(target_os = "macos")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pty_delivery_stop_releases_failed_handoff_for_one_explicit_retry() {
        use crate::runtime::session_runtime::RuntimeEvent;
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "pty-stop");
        let id = "pty-stalled";
        let mut events =
            start_pty_delivery_fixture(&state, root.path(), id, "time.sleep(6)\n").await;
        let application = SessionApplication::new(state.clone());
        let request_state = state.clone();
        let request_id = recommendation_id.clone();
        let mut request = tokio::spawn(async move {
            SessionApplication::new(request_state)
                .accept_recommendation_with_packet(
                    &request_id,
                    id,
                    Some(format!("{}\r", "x".repeat(1024 * 1024))),
                    None,
                )
                .await
        });
        // A frontend timeout leaves the actual delivery in flight.
        assert!(
            tokio::time::timeout(Duration::from_millis(200), &mut request)
                .await
                .is_err()
        );
        assert_eq!(
            application
                .get_recommendation(&recommendation_id)
                .unwrap()
                .unwrap()
                .status,
            RecommendationStatus::Executing
        );
        assert!(matches!(
            application
                .accept_recommendation_with_packet(&recommendation_id, id, None, None,)
                .await,
            Err(RecommendationAcceptError::Conflict)
        ));
        application.delete_session(id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if matches!(events.recv().await, Ok(RuntimeEvent::Ended { .. })) {
                    break;
                }
            }
        })
        .await
        .expect("stop must be processed while the PTY writer is stalled");
        assert!(tokio::time::timeout(Duration::from_secs(2), request)
            .await
            .expect("failed write must acknowledge after child termination")
            .unwrap()
            .is_err());
        let restored = application
            .get_recommendation(&recommendation_id)
            .unwrap()
            .unwrap();
        assert_eq!(restored.status, RecommendationStatus::Proposed);
        assert!(restored.target_session_id.is_none());
        let retry_id = "pty-retry";
        let _retry_events = start_pty_delivery_fixture(
            &state,
            root.path(),
            retry_id,
            "line = b''\n\
             while not line.endswith(b'\\r'):\n    line += os.read(0, 4096)\n\
             time.sleep(6)\n",
        )
        .await;
        let accepted = tokio::time::timeout(
            Duration::from_secs(2),
            application.accept_recommendation_with_packet(
                &recommendation_id,
                retry_id,
                Some("Retry the approved fix.\r".into()),
                None,
            ),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        assert_eq!(accepted.status, RecommendationStatus::Accepted);
        assert_eq!(accepted.target_session_id.as_deref(), Some(retry_id));
        let ws = state.workspace.lock().unwrap();
        let metadata = &ws.as_ref().unwrap().metadata;
        assert!(!metadata
            .read_events(id)
            .iter()
            .any(|e| e.event_type == "taskmaster_fix_requested"));
        assert_eq!(
            metadata
                .read_events(retry_id)
                .iter()
                .filter(|e| e.event_type == "taskmaster_fix_requested")
                .count(),
            1
        );
        drop(ws);
        application.delete_session(retry_id).await.unwrap();
    }

    #[tokio::test]
    async fn pty_delivery_http_cancellation_retains_reservation_until_acknowledgement() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "cancelled-handoff";
        let recommendation_id = proposed_recommendation_id(&state, "cancelled-handoff");
        write_alive_session(&state, root.path(), id);
        let mut handle = attention_test_handle(id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let request_state = state.clone();
        let request_id = recommendation_id.clone();
        let request = tokio::spawn(async move {
            SessionApplication::new(request_state)
                .accept_recommendation_with_packet(&request_id, id, None, None)
                .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input { accepted, .. } =
            control_rx.recv().await.unwrap()
        else {
            panic!("expected input");
        };
        request.abort();
        let _ = request.await;
        let application = SessionApplication::new(state.clone());
        // Even after runtime removal, uncertain delivery must not become
        // dismissible/recoverable while the actual writer retains its input.
        state.sessions.lock().unwrap().remove(id);
        assert!(matches!(
            application.dismiss_recommendation(&recommendation_id),
            Err(RecommendationDismissError::Conflict)
        ));
        accepted.unwrap().send(Ok(())).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                if application
                    .get_recommendation(&recommendation_id)
                    .unwrap()
                    .unwrap()
                    .status
                    == RecommendationStatus::Accepted
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("delivery must finalize even after HTTP cancellation");
        let ws = state.workspace.lock().unwrap();
        assert_eq!(
            ws.as_ref()
                .unwrap()
                .metadata
                .read_events(id)
                .iter()
                .filter(|e| e.event_type == "taskmaster_fix_requested")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn pty_delivery_delayed_dispatch_cannot_reach_resumed_runtime() {
        use crate::runtime::session_runtime::SessionRuntime;
        use std::future::Future;
        use std::task::Poll;
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "pty-delayed-resume";
        let recommendation_id = proposed_recommendation_id(&state, id);
        write_alive_session(&state, root.path(), id);
        let mut handle = attention_test_handle(id, root.path());
        let (original_runtime, original_rx) = SessionRuntime::live(24, 80);
        handle.runtime = original_runtime;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let application = SessionApplication::new(state.clone());
        let mut request = Box::pin(application.accept_recommendation_with_packet(
            &recommendation_id,
            id,
            None,
            None,
        ));
        // Reserve and spawn dispatch without letting the spawned task run yet.
        std::future::poll_fn(|cx| {
            assert!(matches!(request.as_mut().poll(cx), Poll::Pending));
            Poll::Ready(())
        })
        .await;
        let (replacement_runtime, mut replacement_rx) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = replacement_runtime;
        drop(original_rx); // The stopped driver's queue is closed before resume.
        tokio::select! {
            result = &mut request => assert!(matches!(result, Err(RecommendationAcceptError::Conflict))),
            input = replacement_rx.recv() => panic!("old approval reached replacement runtime: {input:?}"),
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => panic!("closed original runtime must resolve delivery"),
        }
        assert_eq!(
            application
                .get_recommendation(&recommendation_id)
                .unwrap()
                .unwrap()
                .status,
            RecommendationStatus::Proposed
        );
    }

    #[tokio::test]
    async fn pty_delivery_same_workspace_reopen_preserves_finalization() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        let id = "pty-workspace-reopen";
        // Real workspace reopen scrubs recommendations whose source metadata
        // was removed; retain the source as well as the delivery target.
        write_alive_session(&state, root.path(), "workflow-accept-session");
        let recommendation_id = proposed_recommendation_id(&state, id);
        write_alive_session(&state, root.path(), id);
        let mut handle = attention_test_handle(id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let request_state = state.clone();
        let request_id = recommendation_id.clone();
        let request = tokio::spawn(async move {
            SessionApplication::new(request_state)
                .accept_recommendation_with_packet(&request_id, id, None, None)
                .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input { accepted, .. } =
            control_rx.recv().await.unwrap()
        else {
            panic!("expected input")
        };
        let original_instance = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .instance_id();
        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        assert_ne!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .workflow_observations
                .instance_id(),
            original_instance
        );
        accepted.unwrap().send(Ok(())).unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(1), request)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(result, Ok(Some(ref recommendation))
            if recommendation.status == RecommendationStatus::Accepted));
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_events(id)
                .iter()
                .filter(|event| event.event_type == "taskmaster_fix_requested")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn pty_delivery_replacement_lease_rejects_stale_finalization() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());
        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        let id = "pty-workspace-replacement";
        write_alive_session(&state, root.path(), "workflow-accept-session");
        let recommendation_id = proposed_recommendation_id(&state, id);
        write_alive_session(&state, root.path(), id);
        let mut handle = attention_test_handle(id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let request_state = state.clone();
        let request_id = recommendation_id.clone();
        let request = tokio::spawn(async move {
            SessionApplication::new(request_state)
                .accept_recommendation_with_packet(&request_id, id, None, None)
                .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input { accepted, .. } =
            control_rx.recv().await.unwrap()
        else {
            panic!("expected input")
        };
        state.sessions.lock().unwrap().remove(id);
        *state.workspace.lock().unwrap() = None;
        // The detached delivery must not keep the old advisory lease alive.
        application
            .open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        accepted.unwrap().send(Ok(())).unwrap();
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(1), request)
                .await
                .unwrap()
                .unwrap(),
            Err(RecommendationAcceptError::Conflict)
        ));
        let workspace = state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().unwrap();
        assert_eq!(
            workspace
                .recommendation_store
                .get(&recommendation_id)
                .unwrap()
                .unwrap()
                .status,
            RecommendationStatus::Executing
        );
        assert!(!workspace
            .metadata
            .read_events(id)
            .iter()
            .any(|event| event.event_type == "taskmaster_fix_requested"));
    }

    #[test]
    fn inert_packet_reporting_refuses_before_mutation_and_keeps_legacy_packets() {
        for version in [1, 2] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = proposed_recommendation_id(&state, "inert-packet");
            let mut recommendation = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&id)
                .unwrap()
                .unwrap();
            recommendation.source_session_ids = vec!["session-source".into()];
            recommendation.assessment = Some(crate::taskmaster::AssessmentProvenance {
                improvement_reference: Some(crate::taskmaster::ImprovementReference {
                    version,
                    intent: crate::taskmaster::ImprovementIntent::Implementation,
                }),
                sql_sources: None,
                readiness_reference: None,
                access_redacted: false,
                id: "improvement-fixture".into(),
                input_fingerprint: "a".repeat(64),
                context_level: crate::taskmaster::runtime::ContextLevel::WorkflowContext,
                excluded_paths: vec![],
            });
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .put(&recommendation)
                .unwrap();
            let mut packet = crate::taskmaster::completion_tests::test_packet();
            packet.subject.workspace_id = recommendation.workspace_id.clone();
            packet.provenance.workspace_id = recommendation.workspace_id.clone();
            packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
            let result = SessionApplication::new(state.clone()).report_completion_packet(
                &recommendation.id,
                "session-source",
                packet,
            );
            if version == 2 {
                assert!(matches!(result, Err(RecommendationPacketError::Conflict)));
            } else {
                assert!(result.unwrap().is_some());
            }
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&recommendation.id)
                .unwrap()
                .unwrap();
            assert_eq!(saved.completion_packet.is_some(), version == 1);
        }
    }

    #[tokio::test]
    async fn accept_recommendation_submits_prompt_and_transitions_status() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let trial = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .trial
            .start()
            .unwrap();
        let recommendation_id = proposed_recommendation_id(&state, "accept-happy");
        let session_id = "accept-target-session";
        write_alive_session(&state, root.path(), session_id);
        let mut handle = attention_test_handle(session_id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.into(), handle);

        let expected_recommendation = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&recommendation_id)
            .unwrap()
            .unwrap();
        let expected_prompt = crate::taskmaster::build_fix_prompt(&expected_recommendation);

        let application = SessionApplication::new(state.clone());
        let recommendation_id_for_task = recommendation_id.clone();
        let mut request = tokio::spawn(async move {
            application
                .accept_recommendation_with_packet(
                    &recommendation_id_for_task,
                    session_id,
                    None,
                    None,
                )
                .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input { data, accepted } = (tokio::select! {
            command = control_rx.recv() => command.unwrap(),
            response = &mut request => panic!("accept returned {:?} before reaching the PTY", response.unwrap()),
        }) else {
            panic!("expected terminal input");
        };
        assert_eq!(data, expected_prompt);
        let reserved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&recommendation_id)
            .unwrap()
            .unwrap();
        assert_eq!(reserved.status, RecommendationStatus::Executing);
        assert_eq!(reserved.target_session_id.as_deref(), Some(session_id));
        let duplicate = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            SessionApplication::new(state.clone()).accept_recommendation_with_packet(
                &recommendation_id,
                session_id,
                None,
                None,
            ),
        )
        .await
        .expect("a reserved recommendation must reject duplicate acceptance");
        assert!(matches!(
            duplicate,
            Err(RecommendationAcceptError::Conflict)
        ));
        assert!(matches!(
            control_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(session_id)
            .iter()
            .all(|event| event.event_type != "taskmaster_fix_requested"));
        accepted.unwrap().send(Ok(())).unwrap();

        let accepted_recommendation = request.await.unwrap().unwrap().unwrap();
        assert_eq!(
            accepted_recommendation.status,
            crate::taskmaster::RecommendationStatus::Accepted
        );
        assert_eq!(
            accepted_recommendation.target_session_id,
            Some(session_id.into())
        );

        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(session_id);
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type == "taskmaster_fix_requested")
                .count(),
            1
        );
        assert_eq!(trial.counts().completed, 0);
        let application = SessionApplication::new(state.clone());
        let history = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .events_dir()
            .join(format!("{session_id}.ndjson"));
        let backup = history.with_extension("bak");
        std::fs::rename(&history, &backup).unwrap();
        std::fs::create_dir(&history).unwrap();
        assert!(matches!(
            application.complete_recommendation_with_packet(
                &recommendation_id,
                session_id,
                None,
                None
            ),
            Err(RecommendationCompleteError::Store(_))
        ));
        assert_eq!(trial.counts().completed, 0);
        std::fs::remove_dir(&history).unwrap();
        std::fs::rename(backup, history).unwrap();
        for _ in 0..2 {
            application
                .complete_recommendation_with_packet(&recommendation_id, session_id, None, None)
                .unwrap()
                .unwrap();
        }
        assert_eq!(trial.counts().completed, 1);
        assert_eq!(trial.counts().missing, 1);
    }

    #[test]
    fn unverified_completion_requires_a_compatible_view_before_events_or_transition() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let session_id = "unverified-completion-target";
        write_alive_session(&state, root.path(), session_id);
        let id = proposed_recommendation_id(&state, "unverified-completion");
        let mut item = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&id)
            .unwrap()
            .unwrap();
        item.assessment = Some(crate::taskmaster::AssessmentProvenance {
            improvement_reference: Some(crate::taskmaster::ImprovementReference {
                version: 3,
                intent: crate::taskmaster::ImprovementIntent::Implementation,
            }),
            sql_sources: None,
            readiness_reference: None,
            access_redacted: false,
            id: "improvement-fixture".into(),
            input_fingerprint: "a".repeat(64),
            context_level: crate::taskmaster::runtime::ContextLevel::SourceCode,
            excluded_paths: vec![],
        });
        item.workspace_id = root.path().to_string_lossy().into_owned();
        item.status = RecommendationStatus::Accepted;
        item.target_session_id = Some(session_id.into());
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .recommendation_store
                .put(&item)
                .unwrap();
        }
        let result = SessionApplication::new(state.clone())
            .complete_recommendation_with_packet(&item.id, session_id, None, None);
        assert!(
            matches!(result, Err(RecommendationCompleteError::Store(crate::taskmaster::store::StoreError::GraphInvariant(ref reason))) if reason == "protocol_upgrade_required")
        );
        let workspace = state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().unwrap();
        assert_eq!(
            workspace
                .recommendation_store
                .get(&item.id)
                .unwrap()
                .unwrap(),
            item
        );
        assert!(!workspace
            .metadata
            .read_events(session_id)
            .iter()
            .any(|event| event.event_type == "taskmaster_fix_completed"));
    }

    fn accept_completion_test_recommendation(
        state: &Arc<AppState>,
        recommendation_id: &str,
        session_id: &str,
        with_packet: bool,
    ) -> Option<CompletionMutationRequest> {
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().recommendation_store;
        let mutation = if with_packet {
            let mut item = store.get(recommendation_id).unwrap().unwrap();
            let mut packet = crate::taskmaster::completion_tests::test_packet();
            packet.source_session_id = item.source_session_ids[0].clone();
            packet.provenance.source_session_id = packet.source_session_id.clone();
            packet.provenance.workspace_id = item.workspace_id.clone();
            packet.subject.workspace_id = item.workspace_id.clone();
            packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
            let mutation = CompletionMutationRequest {
                packet_revision: packet.revision,
                evidence_fingerprint: packet.evidence_fingerprint.clone(),
                idempotency_key: "completion-test-approval".into(),
            };
            item.completion_packet = Some(packet);
            store.put(&item).unwrap();
            store
                .begin_execution_checked(
                    recommendation_id,
                    session_id.into(),
                    "2026-09-07T10:00:00Z".into(),
                    &mutation,
                    "user".into(),
                )
                .unwrap();
            Some(mutation)
        } else {
            store
                .begin_execution(
                    recommendation_id,
                    session_id.into(),
                    "2026-09-07T10:00:00Z".into(),
                )
                .unwrap();
            None
        };
        store
            .complete_execution(recommendation_id, "2026-09-07T10:00:01Z".into())
            .unwrap();
        mutation
    }

    #[test]
    fn complete_recommendation_records_id_and_summary_in_session_history() {
        for with_packet in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let recommendation_id = proposed_recommendation_id(&state, "complete-happy");
            let session_id = "complete-target-session";
            write_alive_session(&state, root.path(), session_id);
            let mutation = accept_completion_test_recommendation(
                &state,
                &recommendation_id,
                session_id,
                with_packet,
            );
            let application = SessionApplication::new(state.clone());
            let completed = application
                .complete_recommendation_with_packet(
                    &recommendation_id,
                    session_id,
                    Some("Verified the fix in the target session.".into()),
                    mutation.clone(),
                )
                .unwrap()
                .unwrap();
            assert_eq!(completed.status, RecommendationStatus::Completed);
            if let Some(mutation) = &mutation {
                assert!(matches!(
                    application.complete_recommendation_with_packet(
                        &recommendation_id,
                        session_id,
                        None,
                        None,
                    ),
                    Err(RecommendationCompleteError::Conflict)
                ));
                let mut stale = mutation.clone();
                stale.packet_revision += 1;
                assert!(matches!(
                    application.complete_recommendation_with_packet(
                        &recommendation_id,
                        session_id,
                        None,
                        Some(stale),
                    ),
                    Err(RecommendationCompleteError::Store(
                        crate::taskmaster::store::StoreError::StalePacket { .. }
                    ))
                ));
            }
            let repeated = application
                .complete_recommendation_with_packet(&recommendation_id, session_id, None, mutation)
                .unwrap()
                .unwrap();
            assert_eq!(repeated, completed);
            let events = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_events(session_id);
            let completions: Vec<_> = events
                .iter()
                .filter(|event| event.event_type == "taskmaster_fix_completed")
                .collect();
            assert_eq!(completions.len(), 1);
            assert_eq!(
                completions[0].recommendation_id.as_deref(),
                Some(recommendation_id.as_str())
            );
            assert_eq!(
                completions[0].summary.as_deref(),
                Some("Verified the fix in the target session.")
            );
            assert_eq!(completions[0].status, "working");
            assert_eq!(completions[0].observed_status.as_deref(), Some("working"));
            assert_eq!(completions[0].source.as_deref(), Some("agent"));
        }
    }

    #[test]
    fn redacted_delivered_assessment_completion_is_target_bound_and_never_persists_supplied_summary(
    ) {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "complete-redacted-assessment");
        let session_id = "complete-redacted-target";
        write_alive_session(&state, root.path(), session_id);

        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().recommendation_store;
            store
                .begin_execution(
                    &recommendation_id,
                    session_id.into(),
                    "2026-09-07T10:00:00Z".into(),
                )
                .unwrap();
            store
                .complete_execution(&recommendation_id, "2026-09-07T10:00:01Z".into())
                .unwrap();
            let mut recommendation = store.get(&recommendation_id).unwrap().unwrap();
            recommendation.assessment = Some(crate::taskmaster::AssessmentProvenance {
                improvement_reference: None,
                sql_sources: None,
                readiness_reference: None,
                access_redacted: false,
                id: "assessment-redacted-later".into(),
                input_fingerprint: "sha256:assessment-input".into(),
                context_level: crate::taskmaster::runtime::ContextLevel::WorkflowContext,
                excluded_paths: Vec::new(),
            });
            crate::taskmaster::assessment_access::redact_recommendation(
                &mut recommendation,
                &crate::taskmaster::runtime::TaskmasterSettings {
                    context_level: crate::taskmaster::runtime::ContextLevel::SessionObservations,
                    ..crate::taskmaster::runtime::TaskmasterSettings::default()
                },
            );
            recommendation.source_session_ids = vec![session_id.into()];
            store.put(&recommendation).unwrap();
        }

        let application = SessionApplication::new(state.clone());
        assert!(matches!(
            application.report_completion_packet(
                &recommendation_id,
                session_id,
                crate::taskmaster::completion_tests::test_packet(),
            ),
            Err(RecommendationPacketError::Store(
                crate::taskmaster::store::StoreError::InvalidTransition
            ))
        ));
        assert!(matches!(
            application.complete_recommendation_with_packet(
                &recommendation_id,
                "another-session",
                Some("private generated completion detail".into()),
                None,
            ),
            Err(RecommendationCompleteError::Conflict)
        ));
        let completed = application
            .complete_recommendation_with_packet(
                &recommendation_id,
                session_id,
                Some("private generated completion detail".into()),
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(completed.status, RecommendationStatus::Completed);
        assert!(completed.assessment.unwrap().access_redacted);

        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(session_id);
        let completions: Vec<_> = events
            .iter()
            .filter(|event| event.event_type == "taskmaster_fix_completed")
            .collect();
        assert_eq!(completions.len(), 1);
        assert_eq!(
            completions[0].summary.as_deref(),
            Some("Taskmaster fix completed.")
        );
        assert!(!completions[0]
            .summary
            .as_deref()
            .unwrap()
            .contains("private generated completion detail"));
    }

    #[test]
    fn complete_recommendation_keeps_accepted_state_when_completion_event_fails() {
        for with_packet in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let recommendation_id = proposed_recommendation_id(&state, "complete-event-failure");
            let session_id = "complete-event-failure-session";
            write_alive_session(&state, root.path(), session_id);
            let mutation = accept_completion_test_recommendation(
                &state,
                &recommendation_id,
                session_id,
                with_packet,
            );
            let (events_dir, accepted) = {
                let workspace = state.workspace.lock().unwrap();
                let workspace = workspace.as_ref().unwrap();
                (
                    workspace.metadata.events_dir(),
                    workspace
                        .recommendation_store
                        .get(&recommendation_id)
                        .unwrap()
                        .unwrap(),
                )
            };
            std::fs::write(events_dir, "not a directory").unwrap();
            let result = SessionApplication::new(state.clone())
                .complete_recommendation_with_packet(
                    &recommendation_id,
                    session_id,
                    Some("The event cannot be persisted.".into()),
                    mutation,
                );
            assert!(matches!(
                result,
                Err(RecommendationCompleteError::Store(
                    crate::taskmaster::store::StoreError::Io(_)
                ))
            ));
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&recommendation_id)
                .unwrap()
                .unwrap();
            assert_eq!(saved, accepted);
        }
    }

    #[tokio::test]
    async fn accept_recommendation_honors_client_supplied_prompt_override() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "accept-override");
        let session_id = "accept-override-session";
        write_alive_session(&state, root.path(), session_id);
        let mut handle = attention_test_handle(session_id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.into(), handle);

        let application = SessionApplication::new(state.clone());
        let recommendation_id_for_task = recommendation_id.clone();
        let mut request = tokio::spawn(async move {
            application
                .accept_recommendation_with_packet(
                    &recommendation_id_for_task,
                    session_id,
                    Some("custom text\r".into()),
                    None,
                )
                .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input { data, accepted } = (tokio::select! {
            command = control_rx.recv() => command.unwrap(),
            response = &mut request => panic!("accept returned {:?} before reaching the PTY", response.unwrap()),
        }) else {
            panic!("expected terminal input");
        };
        assert!(data.starts_with("custom text\n\nTaskmaster recommendation ID: "));
        assert!(data.contains(&format!(
            "GET /taskmaster/recommendations/{recommendation_id}"
        )));
        assert!(data.contains("working-on-recommendation"));
        assert!(data.contains(&format!(
            "POSTing to /taskmaster/recommendations/{recommendation_id}/complete"
        )));
        assert!(data.ends_with(" Do not mark the recommendation complete before verification.\r"));
        accepted.unwrap().send(Ok(())).unwrap();
        assert!(request.await.unwrap().unwrap().is_some());
    }

    #[tokio::test]
    async fn accept_recommendation_rejects_when_target_session_not_alive() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "accept-not-alive");
        let session_id = "accept-ended-session";
        let mut metadata = crate::test_support::test_session_metadata(
            session_id,
            "Ended session",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle = "ended".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let application = SessionApplication::new(state.clone());
        assert!(matches!(
            application
                .accept_recommendation_with_packet(&recommendation_id, session_id, None, None)
                .await,
            Err(RecommendationAcceptError::Conflict)
        ));
    }

    #[tokio::test]
    async fn accept_recommendation_returns_session_not_found_for_unknown_session() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "accept-missing-session");

        let application = SessionApplication::new(state.clone());
        assert!(matches!(
            application
                .accept_recommendation_with_packet(
                    &recommendation_id,
                    "no-such-session",
                    None,
                    None
                )
                .await,
            Err(RecommendationAcceptError::SessionNotFound)
        ));
    }

    #[tokio::test]
    async fn accept_recommendation_rejects_non_proposed_recommendation() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let recommendation_id = proposed_recommendation_id(&state, "accept-non-proposed");
        let session_id = "accept-dismissed-target";
        write_alive_session(&state, root.path(), session_id);

        let application = SessionApplication::new(state.clone());
        application
            .dismiss_recommendation(&recommendation_id)
            .unwrap();

        assert!(matches!(
            application
                .accept_recommendation_with_packet(&recommendation_id, session_id, None, None)
                .await,
            Err(RecommendationAcceptError::Conflict)
        ));
    }

    #[tokio::test]
    async fn accept_recommendation_returns_ok_none_for_unknown_recommendation() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let session_id = "accept-unknown-recommendation-session";
        write_alive_session(&state, root.path(), session_id);

        let application = SessionApplication::new(state.clone());
        assert_eq!(
            application
                .accept_recommendation_with_packet("missing-recommendation", session_id, None, None)
                .await
                .unwrap(),
            None
        );
    }

    #[test]
    fn list_recommendations_returns_recommendations_and_diagnostics_under_the_application() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        {
            let workspace = state.workspace.lock().unwrap();
            for key in ["first-query-observation", "second-query-observation"] {
                workspace
                    .as_ref()
                    .unwrap()
                    .workflow_observations
                    .record_observation(
                        "workflow-query-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        application.refresh_workflow_recommendations();
        let (recommendations, diagnostics) = application.list_recommendations().unwrap();

        assert_eq!(recommendations.len(), 1);
        assert_eq!(
            recommendations[0].source_session_ids,
            ["workflow-query-session"]
        );
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn get_recommendation_returns_persisted_recommendation_under_the_application() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let application = SessionApplication::new(state.clone());

        {
            let workspace = state.workspace.lock().unwrap();
            for key in ["first-query-observation", "second-query-observation"] {
                workspace
                    .as_ref()
                    .unwrap()
                    .workflow_observations
                    .record_observation(
                        "workflow-query-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        application.refresh_workflow_recommendations();
        let expected = application.list_recommendations().unwrap().0.pop().unwrap();

        assert_eq!(
            application.get_recommendation(&expected.id).unwrap(),
            Some(expected)
        );
    }

    #[test]
    fn recommendation_queries_return_conflict_without_a_workspace() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let application = SessionApplication::new(state);

        assert!(matches!(
            application.list_recommendations(),
            Err(RecommendationQueryError::Conflict)
        ));
        assert!(matches!(
            application.get_recommendation("missing"),
            Err(RecommendationQueryError::Conflict)
        ));
    }

    #[test]
    fn contextual_title_refinement_happens_once_and_respects_native_and_user_ownership() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let mut meta = crate::test_support::test_session_metadata(
            "context-title",
            "session titles",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.label_source = metadata::LabelSource::TerminalInput;
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        ws.metadata.write_session(&meta);
        assert_eq!(
            persist_peon_input_label_metadata(
                Some(ws),
                "context-title",
                "Improve session titles",
                false,
                false
            ),
            Some(true)
        );
        assert_eq!(
            persist_peon_input_label_metadata(
                Some(ws),
                "context-title",
                "Sync contextual coding session titles",
                false,
                true
            ),
            Some(true)
        );
        assert_eq!(
            persist_peon_input_label_metadata(
                Some(ws),
                "context-title",
                "Running title tests",
                false,
                true
            ),
            None
        );
        assert_eq!(
            persist_peon_input_label_metadata(
                Some(ws),
                "context-title",
                "Late initial guess",
                false,
                false
            ),
            None
        );
        let stored = ws.metadata.read_session("context-title").unwrap();
        assert_eq!(stored.label, "Sync contextual coding session titles");
        assert!(stored.label_context_refined);
        for source in [metadata::LabelSource::User, metadata::LabelSource::Codex] {
            ws.metadata
                .mutate_session("context-title", WriteScope::NONE, |meta| {
                    meta.label_source = source;
                    meta.label_context_refined = false;
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                persist_peon_input_label_metadata(
                    Some(ws),
                    "context-title",
                    "Inferred replacement",
                    false,
                    true
                ),
                None
            );
        }
    }

    #[test]
    fn persist_peon_inference_preserves_topic_when_activity_changes() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-inference-application";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Peon inference",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let inference = crate::peon::PeonInference {
            observed_status: Some("blocked".into()),
            phase: None,
            summary: Some("Need a decision".into()),
            next_action: None,
            needs_user_input: Some(true),
            detected_question: None,
            suggested_options: None,
            blocker_description: Some("Waiting on review".into()),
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
        let provider_observation = crate::providers::ProviderObservation {
            provider_id: "claude-code".into(),
            provider_label: "Claude Code".into(),
            provider_model: Some("sonnet".into()),
            provider_state: "healthy".into(),
        };

        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            Some(&provider_observation),
            Some("Need a decision"),
            "later",
        );

        assert!(result.inference_persisted);
        assert!(!result.permanent_hold);
        assert_eq!(
            result
                .label_update
                .as_ref()
                .map(|(label, _)| label.as_str()),
            Some("Peon inference")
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
        assert_eq!(stored.observed_status.as_deref(), Some("blocked"));
        assert_eq!(stored.summary.as_deref(), Some("Need a decision"));
        assert_eq!(stored.provider_id.as_deref(), Some("claude-code"));
        assert_eq!(stored.provider_model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn active_codex_hook_keeps_peon_waiting_inference_from_becoming_needs_you() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-inference-codex-hook-authority";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex work",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.observed_status = Some("working".into());
        metadata.attention = Some("working".into());
        metadata.metadata_source = "codex_hook".into();
        metadata.metadata_confidence = 0.99;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let metadata_path = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir()
            .join(format!("{id}.json"));
        let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(metadata_path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(stale)
                    .set_modified(stale),
            )
            .unwrap();

        let mut handle = attention_test_handle(id, root.path());
        handle.active_work_hook = true;
        handle.info.lifecycle_phase = "active".into();
        handle.info.lifecycle = "alive".into();
        handle.info.harness_id = Some("codex".into());
        handle.info.harness = Some("codex".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        handle.info.metadata_source = Some("codex_hook".into());
        handle.info.metadata_confidence = Some(0.99);
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let inference = crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            phase: None,
            summary: Some("Still editing the requested change".into()),
            next_action: None,
            needs_user_input: Some(true),
            detected_question: Some("Should I stop?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            blocker_description: Some("Ambiguous terminal prompt-like output".into()),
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

        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            None,
            Some("Still editing the requested change"),
            "later",
        );

        assert!(result.inference_persisted);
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
        assert_eq!(stored.attention_source(), "peon");
        assert_eq!(stored.metadata_source, "peon");
        assert_eq!(stored.attention_confidence(), 0.8);
        assert_eq!(
            stored.summary.as_deref(),
            Some("Still editing the requested change")
        );
        assert_eq!(
            stored.blocker_description.as_deref(),
            Some("Ambiguous terminal prompt-like output")
        );
        assert_eq!(stored.needs_user_input, None);
        assert_eq!(stored.detected_question, None);
        assert_eq!(stored.suggested_options, None);
    }

    #[test]
    fn authoritative_hook_attention_survives_peon_inference() {
        for (harness, source, origin) in [
            ("claude-code", "claude_hook", "legacy_unknown"),
            ("copilot", "copilot_hook", "legacy_unknown"),
            ("codex", "agent", "harness_hook"),
            ("opencode", "agent", "harness_hook"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = format!("peon-prompt-authority-{harness}");
            let mut metadata = crate::test_support::test_session_metadata(
                &id,
                "Prompt authority",
                &root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            metadata.harness = harness.into();
            metadata.lifecycle_phase = "active".into();
            metadata.lifecycle = "alive".into();
            metadata.observed_status = Some("waiting_for_input".into());
            metadata.attention = Some("needs_you".into());
            metadata.metadata_source = source.into();
            metadata.metadata_confidence = 0.98;
            metadata.needs_user_input = None;
            metadata.provenance.attention_source = Some(source.into());
            metadata.provenance.attention_origin = Some(origin.into());
            metadata.provenance.attention_confidence = Some(0.98);
            metadata.provenance.attention_updated_at =
                Some((chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339());
            metadata.provenance.work_metadata_updated_at =
                metadata.provenance.attention_updated_at.clone();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);

            let mut handle = attention_test_handle(&id, root.path());
            handle.info.harness_id = Some(harness.into());
            handle.info.harness = Some(harness.into());
            handle.info.lifecycle_phase = "active".into();
            handle.info.lifecycle = "alive".into();
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.attention = Some("needs_you".into());
            handle.info.metadata_source = Some(source.into());
            handle.info.metadata_confidence = Some(0.98);
            handle.info.provenance = metadata.provenance.clone();
            if matches!(harness, "codex" | "opencode") {
                let mut tracker =
                    crate::runtime::codex_approval_application::NativeApprovalState::new(
                        handle.runtime.run_generation(),
                    );
                tracker.record_validated_permission(&handle.runtime.attention_owner);
                handle.runtime.native_approval = Some(tracker);
            }
            state.sessions.lock().unwrap().insert(id.clone(), handle);

            let authority = crate::runtime::prompt_authority::registry();
            if matches!(harness, "claude-code" | "copilot") {
                authority.issue(&id, harness, "generation-peon");
                assert_eq!(
                    authority.register_native_id(
                        &id,
                        harness,
                        "generation-peon",
                        "native-peon",
                        false,
                        None,
                    ),
                    crate::runtime::prompt_authority::BindResult::Bound
                );
                assert!(authority.activate(&id, harness, "generation-peon", "native-peon"));
            }

            let inference = crate::peon::PeonInference {
                observed_status: Some("blocked".into()),
                phase: None,
                summary: Some("Still waiting for permission".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Proceed?".into()),
                suggested_options: Some(vec!["yes".into()]),
                blocker_description: Some("Permission dialog is open".into()),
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
            let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
                &id,
                Some(&inference),
                None,
                Some("Still waiting for permission"),
                "later",
            );
            assert!(result.inference_persisted);
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&id)
                .unwrap();
            assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
            assert_eq!(stored.attention.as_deref(), Some("needs_you"));
            assert_eq!(stored.attention_source(), source);
            assert_eq!(stored.attention_confidence(), 0.98);
            assert_eq!(stored.attention_origin(), origin);
            assert_eq!(stored.metadata_source, "peon");
            assert_eq!(
                stored.summary.as_deref(),
                Some("Still waiting for permission")
            );
            assert_eq!(
                stored.blocker_description.as_deref(),
                Some("Permission dialog is open")
            );
            assert_eq!(stored.needs_user_input, None);
            assert_eq!(stored.detected_question, None);
            assert_eq!(stored.suggested_options, None);
            authority.remove(&id);
        }
    }

    #[test]
    fn peon_nonprompt_before_hook_activation_ignores_waiting_for_codex_and_opencode() {
        for harness in ["codex", "opencode"] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = "peon-nonprompt-before-hook";
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                harness,
                &root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            metadata.harness = harness.into();
            metadata.lifecycle = "alive".into();
            metadata.lifecycle_phase = "active".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
            let mut handle = attention_test_handle(id, root.path());
            handle.info.harness_id = Some(harness.into());
            handle.info.harness = Some(harness.into());
            state.sessions.lock().unwrap().insert(id.into(), handle);
            let other_id = "peon-other-active-hook";
            let mut other = attention_test_handle(other_id, root.path());
            other.active_work_hook = true;
            other.info.harness_id = Some(harness.into());
            other.info.harness = Some(harness.into());
            other.info.observed_status = Some("waiting_for_input".into());
            other.info.metadata_source = Some(
                if harness == "opencode" {
                    "agent"
                } else {
                    "codex_hook"
                }
                .into(),
            );
            state
                .sessions
                .lock()
                .unwrap()
                .insert(other_id.into(), other);
            let inference = crate::peon::PeonInference {
                observed_status: Some("waiting_for_input".into()),
                phase: None,
                summary: Some("A question-shaped passage".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Continue?".into()),
                suggested_options: Some(vec!["Yes".into()]),
                blocker_description: Some("Diagnostic survives".into()),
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
            let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
                id,
                Some(&inference),
                None,
                Some("A question-shaped passage"),
                "later",
            );
            assert!(result.inference_persisted, "{harness}");
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(stored.observed_status, None, "{harness}");
            assert_ne!(stored.attention.as_deref(), Some("needs_you"), "{harness}");
            assert_eq!(stored.needs_user_input, None, "{harness}");
            assert_eq!(stored.detected_question, None, "{harness}");
            assert_eq!(stored.suggested_options, None, "{harness}");
            assert_eq!(
                stored.summary.as_deref(),
                Some("A question-shaped passage"),
                "{harness}"
            );
            assert_eq!(
                stored.blocker_description.as_deref(),
                Some("Diagnostic survives"),
                "{harness}"
            );
        }
    }

    #[test]
    fn peon_nonprompt_reconciles_old_wait_with_unknown_or_working() {
        for harness in ["codex", "opencode"] {
            for next_status in [None, Some("working")] {
                let root = tempfile::tempdir().unwrap();
                let state = crate::test_support::test_app_state_with_workspace(root.path());
                let id = "peon-nonprompt-old-wait";
                let mut metadata = crate::test_support::test_session_metadata(
                    id,
                    harness,
                    &root.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                );
                metadata.harness = harness.into();
                metadata.lifecycle = "alive".into();
                metadata.lifecycle_phase = "active".into();
                metadata.metadata_source = "peon".into();
                metadata.observed_status = Some("waiting_for_input".into());
                metadata.attention = Some("needs_you".into());
                metadata.needs_user_input = Some(true);
                metadata.detected_question = Some("Old question".into());
                metadata.suggested_options = Some(vec!["Old option".into()]);
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .write_session(&metadata);
                let mut handle = attention_test_handle(id, root.path());
                handle.info.harness_id = Some(harness.into());
                handle.info.harness = Some(harness.into());
                handle.info.observed_status = Some("waiting_for_input".into());
                handle.info.attention = Some("needs_you".into());
                handle.info.needs_user_input = Some(true);
                handle.info.detected_question = Some("Old question".into());
                handle.info.suggested_options = Some(vec!["Old option".into()]);
                handle.info.metadata_source = Some("peon".into());
                state.sessions.lock().unwrap().insert(id.into(), handle);
                let inference = crate::peon::PeonInference {
                    observed_status: next_status.map(str::to_string),
                    phase: None,
                    summary: Some("New summary".into()),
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
                let result = SessionApplication::new(state.clone())
                    .persist_peon_observation_for_test(
                        id,
                        Some(&inference),
                        None,
                        Some("New summary"),
                        "later",
                    );
                assert!(result.inference_persisted, "{harness} {next_status:?}");
                let stored = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap();
                assert_eq!(stored.observed_status.as_deref(), next_status, "{harness}");
                assert_ne!(stored.attention.as_deref(), Some("needs_you"), "{harness}");
                assert_eq!(stored.needs_user_input, None, "{harness}");
                assert_eq!(stored.detected_question, None, "{harness}");
                assert_eq!(stored.suggested_options, None, "{harness}");
                assert_eq!(stored.summary.as_deref(), Some("New summary"), "{harness}");
                let projected = crate::session_projection::SessionProjection::new(state.clone())
                    .list()
                    .unwrap()
                    .into_iter()
                    .find(|session| session.id == id)
                    .unwrap();
                assert_eq!(
                    projected.observed_status.as_deref(),
                    next_status,
                    "{harness}"
                );
                assert_ne!(
                    projected.attention.as_deref(),
                    Some("needs_you"),
                    "{harness}"
                );
            }
        }
    }

    #[test]
    fn peon_preserves_opencode_hook_attention_past_overwrite_window() {
        for (status, attention) in [
            ("waiting_for_input", "needs_you"),
            ("working", "working"),
            ("idle", "idle"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = "peon-opencode-hook";
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                "OpenCode",
                &root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            metadata.harness = "opencode".into();
            metadata.lifecycle = "alive".into();
            metadata.lifecycle_phase = "active".into();
            metadata.observed_status = Some(status.into());
            metadata.attention = Some(attention.into());
            metadata.metadata_source = "agent".into();
            metadata.metadata_confidence = 0.97;
            metadata.provenance.attention_source = Some("agent".into());
            metadata.provenance.attention_origin = Some("direct_agent".into());
            metadata.provenance.attention_confidence = Some(0.97);
            metadata.provenance.attention_updated_at = Some("2026-09-26T12:00:00Z".into());
            let path = {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata;
                store.write_session(&metadata);
                store.sessions_dir().join(format!("{id}.json"))
            };
            let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_accessed(stale)
                        .set_modified(stale),
                )
                .unwrap();
            let mut handle = attention_test_handle(id, root.path());
            handle.active_work_hook = true;
            handle.info.harness_id = Some("opencode".into());
            handle.info.harness = Some("opencode".into());
            handle.info.observed_status = Some(status.into());
            handle.info.attention = Some(attention.into());
            handle.info.metadata_source = Some("agent".into());
            handle.info.metadata_confidence = Some(0.97);
            state.sessions.lock().unwrap().insert(id.into(), handle);
            let inference = crate::peon::PeonInference {
                observed_status: Some(
                    match status {
                        "idle" => "working",
                        "working" => "done",
                        _ => "stale",
                    }
                    .into(),
                ),
                phase: None,
                summary: Some("New summary".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Untrusted question?".into()),
                suggested_options: Some(vec!["Sure".into()]),
                blocker_description: Some("New diagnostic".into()),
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
            assert!(
                SessionApplication::new(state.clone())
                    .persist_peon_observation_for_test(
                        id,
                        Some(&inference),
                        None,
                        Some("New summary"),
                        "later",
                    )
                    .inference_persisted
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
            assert_eq!(stored.observed_status.as_deref(), Some(status));
            assert_eq!(stored.attention.as_deref(), Some(attention));
            assert_eq!(stored.attention_source(), "agent");
            assert_eq!(stored.attention_origin(), "direct_agent");
            assert_eq!(
                stored.provenance.attention_updated_at.as_deref(),
                Some("2026-09-26T12:00:00Z")
            );
            assert_eq!(stored.metadata_source, "peon");
            assert_eq!(stored.attention_confidence(), 0.97);
            assert_eq!(stored.summary.as_deref(), Some("New summary"));
            assert_eq!(
                stored.blocker_description.as_deref(),
                Some("New diagnostic")
            );
            assert_eq!(stored.needs_user_input, None);
            assert_eq!(stored.detected_question, None);
            assert_eq!(stored.suggested_options, None);
        }
    }

    #[test]
    fn peon_nonprompt_is_scoped_to_the_target_harness_and_live_authority() {
        for (harness, active_hook, lifecycle, phase, has_handle, expected_wait) in [
            ("opencode", false, "alive", "active", true, false),
            ("opencode", false, "alive", "active", false, false),
            ("codex", false, "alive", "active", false, false),
            ("opencode", true, "ended", "ended", true, false),
            ("codex", true, "alive", "inactive", true, false),
            ("claude-code", false, "alive", "active", true, true),
            ("generic-shell", false, "alive", "active", true, true),
            ("copilot", false, "alive", "active", true, true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let id = "peon-policy-boundary";
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                harness,
                &root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            metadata.harness = harness.into();
            metadata.lifecycle = lifecycle.into();
            metadata.lifecycle_phase = phase.into();
            metadata.metadata_source = "peon".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
            let mut handle = attention_test_handle(id, root.path());
            handle.info.harness_id = Some(harness.into());
            handle.info.harness = Some(harness.into());
            handle.info.lifecycle = lifecycle.into();
            handle.info.lifecycle_phase = phase.into();
            handle.active_work_hook = active_hook;
            if has_handle {
                state.sessions.lock().unwrap().insert(id.into(), handle);
            }
            let inference = crate::peon::PeonInference {
                observed_status: Some("waiting_for_input".into()),
                phase: None,
                summary: Some("Summary".into()),
                next_action: None,
                needs_user_input: Some(true),
                detected_question: Some("Question?".into()),
                suggested_options: Some(vec!["Option".into()]),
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
            assert!(
                SessionApplication::new(state.clone())
                    .persist_peon_observation_for_test(
                        id,
                        Some(&inference),
                        None,
                        Some("Summary"),
                        "later",
                    )
                    .inference_persisted,
                "{harness} {lifecycle} {phase}"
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
            assert_eq!(
                stored.observed_status.as_deref() == Some("waiting_for_input"),
                expected_wait,
                "{harness} {lifecycle} {phase}"
            );
            assert_eq!(
                stored.detected_question.is_some(),
                expected_wait,
                "{harness} {lifecycle} {phase}"
            );
        }
    }

    #[test]
    fn peon_nonprompt_does_not_override_user_attention() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-user-override";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "OpenCode",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "opencode".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "user".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        metadata.needs_user_input = Some(true);
        metadata.detected_question = Some("User-owned question".into());
        metadata.suggested_options = Some(vec!["User option".into()]);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness_id = Some("opencode".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let inference = crate::peon::PeonInference {
            observed_status: Some("working".into()),
            phase: None,
            summary: Some("Untrusted summary".into()),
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
        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            None,
            Some("Untrusted summary"),
            "later",
        );
        assert!(!result.inference_persisted);
        assert!(result.permanent_hold);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.metadata_source, "user");
        assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(stored.attention.as_deref(), Some("needs_you"));
        assert_eq!(stored.needs_user_input, Some(true));
        assert_eq!(
            stored.detected_question.as_deref(),
            Some("User-owned question")
        );
        assert_eq!(stored.suggested_options, Some(vec!["User option".into()]));
        assert_eq!(stored.summary, None);
    }

    #[test]
    fn active_codex_hook_stays_authoritative_after_input_becomes_process_sourced() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-inference-codex-after-input";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Codex approval",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "codex".into();
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        metadata.needs_user_input = Some(true);
        metadata.detected_question = Some("Approve?".into());
        metadata.metadata_source = "peon".into();
        metadata.provenance.attention_source = Some("agent".into());
        metadata.provenance.attention_confidence = Some(1.0);
        metadata.provenance.attention_origin = Some("harness_hook".into());
        metadata.metadata_confidence = 1.0;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut handle = attention_test_handle(id, root.path());
        handle.active_work_hook = true;
        handle.info.lifecycle_phase = "active".into();
        handle.info.lifecycle = "alive".into();
        handle.info.harness_id = Some("codex".into());
        handle.info.harness = Some("codex".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        handle.info.needs_user_input = Some(true);
        handle.info.detected_question = Some("Approve?".into());
        handle.info.metadata_source = Some("codex_hook".into());
        handle.info.metadata_confidence = Some(1.0);
        handle.info.provenance = metadata.provenance.clone();
        let mut tracker = crate::runtime::codex_approval_application::NativeApprovalState::new(
            handle.runtime.run_generation(),
        );
        tracker.record_validated_permission(&handle.runtime.attention_owner);
        handle.runtime.native_approval = Some(tracker);
        state.sessions.lock().unwrap().insert(id.into(), handle);

        crate::runtime::terminal_runtime::record_terminal_input(&state, id, "y\r");

        let after_input = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(after_input.observed_status.as_deref(), Some("working"));
        assert_eq!(after_input.attention_source(), "process");
        assert_eq!(after_input.metadata_source, "peon");

        let inference = crate::peon::PeonInference {
            observed_status: Some("waiting_for_input".into()),
            phase: None,
            summary: Some("Codex is still applying the change".into()),
            next_action: None,
            needs_user_input: Some(true),
            detected_question: Some("Should I stop?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            blocker_description: Some("Prompt-like terminal output".into()),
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

        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            None,
            Some("Codex is still applying the change"),
            "later",
        );

        assert!(result.inference_persisted);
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
        assert_eq!(stored.metadata_source, "peon");
        assert_eq!(stored.attention_confidence(), 0.8);
        assert_eq!(
            stored.blocker_description.as_deref(),
            Some("Prompt-like terminal output")
        );
        assert_eq!(stored.needs_user_input, None);
        assert_eq!(stored.detected_question, None);
        assert_eq!(stored.suggested_options, None);
    }

    #[test]
    fn persist_peon_inference_reports_user_source_as_permanent_hold() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-inference-user-hold";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "User topic",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.metadata_source = "user".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let inference = crate::peon::PeonInference {
            observed_status: Some("blocked".into()),
            phase: None,
            summary: Some("Should not land".into()),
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

        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            None,
            Some("Should not land"),
            "later",
        );

        assert!(!result.inference_persisted);
        assert!(result.permanent_hold);
        assert!(result.label_update.is_none());
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.summary, None);
        assert_eq!(stored.metadata_source, "user");
    }

    #[test]
    fn stale_integration_probe_cannot_revoke_a_replacement_generation() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-authority-probe-generation-race";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let application = SessionApplication::new(state.clone());
        let old_generation = "probe-observed-generation";
        let new_generation = "replacement-generation";
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", old_generation, Some("old-native"));
        assert!(authority.activate(id, "claude-code", old_generation, "old-native"));
        let snapshot =
            application.snapshot_prompt_authority_for_harness("claude-code", root.path());

        authority.issue_with_native_id(id, "claude-code", new_generation, Some("new-native"));
        assert!(authority.activate(id, "claude-code", new_generation, "new-native"));
        application
            .revoke_prompt_authority_snapshot(snapshot)
            .unwrap();

        assert!(authority.generation_matches(id, "claude-code", new_generation));
        assert!(authority.is_active(id));
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        authority.remove(id);
    }

    #[test]
    fn revoking_inactive_prompt_authority_preserves_peon_fallback_attention() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-authority-inactive-revoke";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude fallback",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "peon".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("peon".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "revoke-inactive-generation",
            Some("native"),
        );

        let _ = SessionApplication::new(state.clone())
            .revoke_prompt_authority_for_harness("claude-code");

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert_eq!(saved.metadata_source, "peon");
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions.get(id).unwrap().info.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert!(!authority.generation_matches(id, "claude-code", "revoke-inactive-generation"));
        authority.remove(id);
    }

    #[test]
    fn revoking_active_prompt_authority_preserves_user_owned_attention() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-authority-user-revoke";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude user attention",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "user".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("user".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", "revoke-user-generation", Some("native"));
        assert!(authority.activate(id, "claude-code", "revoke-user-generation", "native"));

        SessionApplication::new(state.clone())
            .revoke_prompt_authority_for_harness("claude-code")
            .unwrap();

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert_eq!(saved.metadata_source, "user");
        assert!(!authority.is_active(id));
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions.get(id).unwrap().info.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        authority.remove(id);
    }

    #[tokio::test]
    async fn failed_prompt_authority_demotion_revokes_now_and_retries_tuple_clear_without_peon() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-authority-revoke-write-fails";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.observed_status = Some("waiting_for_input".into());
        metadata.attention = Some("needs_you".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "revoke-failure-generation",
            Some("native"),
        );
        assert!(authority.activate(id, "claude-code", "revoke-failure-generation", "native"));
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_workspace_memory(&metadata::WorkspaceMemory {
                active_harness_ids: vec!["claude-code".into()],
                ..metadata::WorkspaceMemory::default()
            });
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();

        let application = SessionApplication::new(state.clone());
        assert!(application.set_active_harnesses_at(Vec::new(), 0).is_err());
        let active_memory = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_workspace_memory()
            .unwrap();
        assert!(active_memory.active_harness_ids.is_empty());
        assert!(!authority.is_active(id));

        let _ = application.revoke_prompt_authority_for_harness("claude-code");

        assert!(
            !authority.is_active(id),
            "revocation must not wait for persistence"
        );
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert!(
            state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .unwrap()
                .runtime
                .prompt_tuple_clear_pending
        );
        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                let cleared = !state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(id)
                    .unwrap()
                    .runtime
                    .prompt_tuple_clear_pending;
                if cleared {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("authority retry clears revoked attention without a Peon observation");
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert!(saved.observed_status.is_none());
        assert!(saved.attention.is_none());
        assert!(
            !state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .unwrap()
                .runtime
                .prompt_tuple_clear_pending
        );
        authority.remove(id);
    }

    #[test]
    fn prompt_tuple_clear_retry_stops_at_a_missing_or_replaced_workspace() {
        for (workspace_replaced, runtime_replaced) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let root = tempfile::tempdir().unwrap();
            let other_root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let other = crate::test_support::test_app_state_with_workspace(other_root.path());
            let original_workspace = state.workspace.lock().unwrap().take().unwrap();
            let replacement_workspace = other.workspace.lock().unwrap().take().unwrap();
            let id = "prompt-tuple-clear-workspace-replaced";
            let mut meta = crate::test_support::test_session_metadata(
                id,
                "Prompt retry",
                root.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.metadata_source = "claude_hook".into();
            meta.observed_status = Some("waiting_for_input".into());
            meta.attention = Some("needs_you".into());
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Retain this question?".into());
            meta.suggested_options = Some(vec!["Retain".into()]);
            for workspace in [&original_workspace, &replacement_workspace] {
                workspace.metadata.write_session(&meta);
            }
            let paths = [&original_workspace, &replacement_workspace]
                .map(|workspace| workspace.metadata.sessions_dir().join(format!("{id}.json")));
            let before = paths.each_ref().map(|path| std::fs::read(path).unwrap());
            *state.workspace.lock().unwrap() = workspace_replaced.then_some(replacement_workspace);
            let mut handle = attention_test_handle(id, root.path());
            let original_runtime = handle.runtime.identity();
            if runtime_replaced {
                handle.runtime = attention_test_handle(id, root.path()).runtime;
            }
            handle.runtime.prompt_tuple_clear_pending = true;
            handle.runtime.prompt_tuple_clear_retry_scheduled = true;
            handle.info.observed_status = meta.observed_status.clone();
            handle.info.attention = meta.attention.clone();
            handle.info.needs_user_input = meta.needs_user_input;
            handle.info.detected_question = meta.detected_question.clone();
            handle.info.suggested_options = meta.suggested_options.clone();
            let live_before = serde_json::to_value(&handle.info).unwrap();
            state.sessions.lock().unwrap().insert(id.into(), handle);

            assert!(
                !SessionApplication::new(state.clone()).retry_prompt_tuple_clear_once(
                    id,
                    &original_runtime,
                    root.path(),
                )
            );
            let sessions = state.sessions.lock().unwrap();
            let handle = &sessions[id];
            assert_eq!(
                handle.runtime.prompt_tuple_clear_retry_scheduled,
                runtime_replaced
            );
            assert!(handle.runtime.prompt_tuple_clear_pending);
            assert_eq!(serde_json::to_value(&handle.info).unwrap(), live_before);
            assert_eq!(paths.map(|path| std::fs::read(path).unwrap()), before);
        }
    }

    #[test]
    fn failed_prompt_reset_clear_deactivates_and_retries_queued_wait() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-reset-clear-write-fails";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.observed_status = Some("working".into());
        metadata.attention = Some("working".into());
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("replacement-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "reset-failure-generation",
            Some("old-native"),
        );
        assert!(authority.activate(id, "claude-code", "reset-failure-generation", "old-native"));
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert_eq!(
            authority.register_native_id(
                id,
                "claude-code",
                "reset-failure-generation",
                "replacement-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        assert!(authority.queue_prompt_wait(
            id,
            "claude-code",
            "reset-failure-generation",
            "replacement-native",
            "permission_prompt",
            None,
            1,
            0,
            None,
        ));

        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        let application = SessionApplication::new(state.clone());
        assert!(authority.acknowledge_reset(id).is_some());
        application.commit_prompt_identity_reset(id);

        assert!(
            !authority.is_active(id),
            "failed persistence must demote immediately"
        );
        assert!(authority.identity_reset_pending(id));
        {
            let sessions = state.sessions.lock().unwrap();
            let handle = sessions.get(id).unwrap();
            assert!(handle.runtime.prompt_tuple_clear_pending);
            assert!(handle.info.attention.is_none());
        }

        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        application.persist_peon_observation_for_test(id, None, None, None, "later");

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert!(!authority.identity_reset_pending(id));
        assert!(authority.is_active(id));
        let sessions = state.sessions.lock().unwrap();
        assert!(!sessions.get(id).unwrap().runtime.prompt_tuple_clear_pending);
        assert_eq!(
            sessions
                .get(id)
                .unwrap()
                .runtime
                .active_prompt_kind
                .as_ref(),
            Some(&crate::runtime::session_runtime::RuntimePromptKind::Permission)
        );
        drop(sessions);
        authority.remove(id);
    }

    #[test]
    fn late_identity_binding_after_reset_preserves_newer_peon_attention() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-reset-clear-race";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("old-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "reset-clear-race-generation",
            Some("old-native"),
        );
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert!(authority.acknowledge_reset(id).is_some());

        let application = SessionApplication::new(state.clone());
        application.commit_prompt_identity_reset(id);
        assert!(authority.reset_prompt_tuple_clear_applied(id));
        let mut newer_prompt = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        newer_prompt.metadata_source = "peon".into();
        newer_prompt.observed_status = Some("waiting_for_input".into());
        newer_prompt.attention = Some("needs_you".into());
        newer_prompt.needs_user_input = Some(true);
        newer_prompt.detected_question = Some("New question?".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&newer_prompt);

        assert_eq!(
            authority.register_native_id(
                id,
                "claude-code",
                "reset-clear-race-generation",
                "late-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        application.commit_prompt_identity_reset(id);

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            saved
                .resume
                .and_then(|resume| resume.harness_session_id)
                .as_deref(),
            Some("late-native")
        );
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert_eq!(saved.detected_question.as_deref(), Some("New question?"));
        assert!(!authority.reset_commit_pending(id));
        authority.remove(id);
    }

    #[test]
    fn refused_records_keep_live_attention_and_report_the_failed_revocation() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-revoke-refused";
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.observed_status = Some("needs_you".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        {
            let mut guard = state.workspace.lock().unwrap();
            let ws = guard.as_mut().unwrap();
            ws.metadata = metadata::MetadataStore::with_storage(
                &ws.metadata.root_path(),
                SessionStorage::ActivatedSql,
            );
        }
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", "refused-generation", Some("native"));
        assert!(authority.activate(id, "claude-code", "refused-generation", "native"));
        let application = SessionApplication::new(state.clone());
        let assert_kept = || {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            assert_eq!(handle.info.observed_status.as_deref(), Some("needs_you"));
            assert!(std::mem::take(
                &mut handle.runtime.prompt_tuple_clear_pending
            ));
        };

        application.mark_prompt_identity_reset_pending(id, false);
        assert_kept();

        assert!(authority.activate(id, "claude-code", "refused-generation", "native"));
        assert!(application
            .revoke_prompt_authority_for_harness("claude-code")
            .is_err());
        assert!(!authority.is_active(id));
        assert_kept();
        authority.remove(id);
    }

    #[test]
    fn failed_reset_identity_persistence_demotes_and_retries() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-reset-identity-write-fails";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.observed_status = Some("needs_you".into());
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("old-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.observed_status = Some("needs_you".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "reset-identity-write-generation",
            Some("old-native"),
        );
        assert!(authority.activate(
            id,
            "claude-code",
            "reset-identity-write-generation",
            "old-native"
        ));
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert_eq!(
            authority.register_native_id(
                id,
                "claude-code",
                "reset-identity-write-generation",
                "replacement-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        assert!(authority.acknowledge_reset(id).is_some());

        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        let application = SessionApplication::new(state.clone());
        application.commit_prompt_identity_reset(id);
        assert!(!authority.is_active(id));
        assert!(authority.identity_reset_pending(id));
        assert!(
            state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .unwrap()
                .runtime
                .prompt_tuple_clear_pending
        );

        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        application.persist_peon_observation_for_test(id, None, None, None, "recovered");
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            saved
                .resume
                .and_then(|resume| resume.harness_session_id)
                .as_deref(),
            Some("replacement-native")
        );
        assert!(saved.observed_status.is_none());
        assert!(!authority.identity_reset_pending(id));
        assert!(!authority.is_active(id));
        authority.remove(id);
    }

    #[tokio::test]
    async fn queued_prompt_wait_retries_after_tuple_clear_already_succeeded() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-reset-wait-write-fails";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("replacement-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "queued-wait-retry-generation",
            Some("old-native"),
        );
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert_eq!(
            authority.register_native_id(
                id,
                "claude-code",
                "queued-wait-retry-generation",
                "replacement-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        assert!(authority.queue_prompt_wait(
            id,
            "claude-code",
            "queued-wait-retry-generation",
            "replacement-native",
            "permission_prompt",
            None,
            1,
            0,
            None,
        ));
        assert!(authority.acknowledge_reset(id).is_some());
        assert!(authority.complete_reset(id).is_some());

        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        let application = SessionApplication::new(state.clone());
        application.persist_peon_observation_for_test(id, None, None, None, "blocked");
        assert!(authority.identity_reset_pending(id));
        assert!(!authority.is_active(id));

        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert!(!authority.identity_reset_pending(id));
        assert!(authority.is_active(id));
        authority.remove(id);
    }

    #[test]
    fn stale_copilot_prompt_does_not_fall_through_while_a_queued_wait_is_pending() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "copilot-stale-queued-wait";
        let generation = "stale-queued-wait-generation";
        let token = "stale-queued-wait-token";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Copilot prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "copilot".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "agent".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("replacement-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("agent".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(id, token.into());

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "copilot", generation, Some("old-native"));
        assert!(authority.reserve_reset(id, "copilot", "/new"));
        let reset_at = chrono::Utc::now() + chrono::Duration::seconds(1);
        assert_eq!(
            authority.register_native_id(
                id,
                "copilot",
                generation,
                "replacement-native",
                true,
                Some(reset_at),
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        let newer_prompt_at = reset_at + chrono::Duration::seconds(2);
        assert!(authority.queue_prompt_wait(
            id,
            "copilot",
            generation,
            "replacement-native",
            "elicitation_dialog",
            Some(newer_prompt_at),
            1,
            0,
            None,
        ));
        assert!(authority.acknowledge_reset(id).is_some());
        assert!(authority.complete_reset(id).is_some());

        // A failed queued wait write leaves the already-committed replacement
        // identity and reset reservation in place while storage recovers.
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .merge_prompt_authority_wait(id),
            metadata::AttentionMergeResult::PersistFailed
        );
        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();

        let observed = (newer_prompt_at - chrono::Duration::seconds(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
        let result = SessionApplication::new(state.clone()).report_prompt_attention(
            PromptAttentionRequest {
                id,
                source: "copilot_hook",
                event: Some("notification"),
                notification_type: Some("permission_prompt"),
                native_session_id: "replacement-native",
                status: "waiting_for_input",
                generation: Some(generation),
                observed_at: Some(&observed),
                cwd: None,
                token: Some(token),
            },
        );
        assert_eq!(result, Err(SessionError::EmptyBadRequest));
        assert!(!authority.is_active(id));
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert!(saved.observed_status.is_none());
        assert!(saved.attention.is_none());
        authority.remove(id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
    }

    fn assert_prompt_wait_provenance_case(queued: bool, source: &str, confidence: f64) {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = format!("prompt-provenance-{queued}-{source}");
        let mut metadata = crate::test_support::test_session_metadata(
            &id,
            "Prompt provenance",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "agent".into();
        metadata.metadata_confidence = 0.6;
        metadata.provenance.attention_source = Some(source.into());
        metadata.provenance.attention_confidence = Some(confidence);
        metadata.provenance.attention_origin = Some("direct_agent".into());
        metadata.provenance.attention_updated_at = Some("2026-10-03T11:59:00Z".into());
        metadata.observed_status = Some("working".into());
        metadata.attention = Some("working".into());
        if source == "user" {
            metadata.needs_user_input = Some(true);
            metadata.detected_question = Some("Keep the user override?".into());
            metadata.suggested_options = Some(vec!["Yes".into()]);
        }
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("native-session".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(&id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some(metadata.metadata_source.clone());
        handle.info.metadata_confidence = Some(metadata.metadata_confidence);
        handle.info.provenance = metadata.provenance.clone();
        handle.info.observed_status = metadata.observed_status.clone();
        handle.info.attention = metadata.attention.clone();
        handle.info.needs_user_input = metadata.needs_user_input;
        handle.info.detected_question = metadata.detected_question.clone();
        handle.info.suggested_options = metadata.suggested_options.clone();
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.clone(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            &id,
            "claude-code",
            "generation",
            Some(if queued {
                "old-native"
            } else {
                "native-session"
            }),
        );
        crate::runtime::terminal_runtime::set_workflow_report_token(&id, "token".into());
        let application = SessionApplication::new(state.clone());
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        let path = sessions_dir.join(format!("{id}.json"));
        let failed_write_path = sessions_dir.join(format!("{id}.json.write-blocked"));
        let before_bytes = std::fs::read(&path).unwrap();
        let assert_failed_write = || {
            assert!(!authority.is_active(&id));
            assert_eq!(std::fs::read(&path).unwrap(), before_bytes);
            let sessions = state.sessions.lock().unwrap();
            let handle = sessions.get(&id).unwrap();
            assert_eq!(handle.info.observed_status, metadata.observed_status);
            assert_eq!(
                handle.info.provenance.attention_source,
                metadata.provenance.attention_source
            );
            assert_eq!(
                handle.info.provenance.attention_confidence,
                metadata.provenance.attention_confidence
            );
            assert!(handle.runtime.active_prompt_kind.is_none());
        };
        if !queued && source != "user" {
            std::fs::create_dir(&failed_write_path).unwrap();
            assert_eq!(
                application.report_prompt_attention(PromptAttentionRequest {
                    id: &id,
                    source: "claude_hook",
                    event: Some("Notification"),
                    notification_type: Some("permission_prompt"),
                    native_session_id: "native-session",
                    status: "waiting_for_input",
                    generation: Some("generation"),
                    observed_at: Some("2026-10-03T12:00:00.000000Z"),
                    cwd: None,
                    token: Some("token"),
                }),
                Err(SessionError::Internal("application operation failed"))
            );
            assert_failed_write();
            std::fs::remove_dir(&failed_write_path).unwrap();
        }
        if queued {
            assert!(authority.reserve_reset(&id, "claude-code", "/clear"));
            assert_eq!(
                authority.register_native_id(
                    &id,
                    "claude-code",
                    "generation",
                    "native-session",
                    true,
                    None
                ),
                crate::runtime::prompt_authority::BindResult::Held
            );
        }
        let result = application.report_prompt_attention(PromptAttentionRequest {
            id: &id,
            source: "claude_hook",
            event: Some("Notification"),
            notification_type: Some("permission_prompt"),
            native_session_id: "native-session",
            status: "waiting_for_input",
            generation: Some("generation"),
            observed_at: Some("2026-10-03T12:00:00.000000Z"),
            cwd: None,
            token: Some("token"),
        });
        if queued {
            assert_eq!(result, Err(SessionError::Accepted));
            assert!(authority.acknowledge_reset(&id).is_some());
            let commit = authority.complete_reset(&id).unwrap();
            let wait = commit.queued_prompt_wait.unwrap();
            if source != "user" {
                std::fs::create_dir(&failed_write_path).unwrap();
                assert!(!application.apply_queued_prompt_wait(&id, &wait, None));
                assert_failed_write();
                std::fs::remove_dir(&failed_write_path).unwrap();
            }
            assert!(application.apply_queued_prompt_wait(&id, &wait, None));
            authority.finish_queued_prompt_wait(&id, wait.receipt_sequence);
        } else {
            assert_eq!(result, Ok(()));
        }
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        let inference = peon::PeonInference {
            observed_status: Some("blocked".into()),
            phase: None,
            summary: None,
            next_action: None,
            needs_user_input: Some(true),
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
        application.persist_peon_observation_for_test(&id, Some(&inference), None, None, "later");
        let after = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        assert_eq!(
            after.observed_status, saved.observed_status,
            "queued={queued}, source={source}"
        );
        assert_eq!(after.attention, saved.attention);
        assert_eq!(after.needs_user_input, saved.needs_user_input);
        assert_eq!(after.detected_question, saved.detected_question);
        assert_eq!(after.suggested_options, saved.suggested_options);
        assert_eq!(
            after.provenance.attention_source,
            saved.provenance.attention_source
        );
        assert_eq!(
            after.observed_status.as_deref(),
            Some(if source == "user" {
                "working"
            } else {
                "waiting_for_input"
            })
        );
        {
            let sessions = state.sessions.lock().unwrap();
            let info = &sessions.get(&id).unwrap().info;
            assert_eq!(
                info.provenance.attention_source,
                saved.provenance.attention_source
            );
            assert_eq!(
                info.provenance.attention_confidence,
                saved.provenance.attention_confidence
            );
            assert_eq!(
                info.provenance.attention_origin,
                saved.provenance.attention_origin
            );
            assert_eq!(
                info.provenance.attention_updated_at,
                saved.provenance.attention_updated_at
            );
            assert_eq!(info.metadata_source.as_deref(), Some("agent"));
            assert_eq!(info.metadata_confidence, Some(0.6));
        }
        crate::runtime::terminal_runtime::clear_workflow_report_token(&id);
        authority.remove(&id);
    }

    fn prompt_wait_provenance_survives_peon(queued: bool) {
        for (source, confidence) in [
            ("peon", 0.8),
            ("agent", 0.7),
            ("process", 0.4),
            ("user", 0.9),
        ] {
            assert_prompt_wait_provenance_case(queued, source, confidence);
        }
    }

    #[test]
    fn direct_authenticated_prompt_wait_preserves_committed_provenance_through_peon() {
        prompt_wait_provenance_survives_peon(false);
    }

    #[test]
    fn queued_authenticated_prompt_wait_preserves_committed_provenance_through_peon() {
        prompt_wait_provenance_survives_peon(true);
    }

    #[test]
    fn accepting_hook_prompt_clears_initial_work_fallback() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-clears-startup-work-fallback";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude initial prompt",
            &root.path().display().to_string(),
            "working",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("native-session".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.resume = metadata.resume.clone();
        handle.pending_work_signal =
            Some(crate::runtime::session_runtime::arm_pending_work_signal(
                "initial prompt",
                tokio::time::Instant::now(),
                std::time::Duration::ZERO,
            ));
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "prompt-generation",
            Some("native-session"),
        );
        crate::runtime::terminal_runtime::set_workflow_report_token(id, "test-token".into());

        SessionApplication::new(state.clone())
            .report_prompt_attention(PromptAttentionRequest {
                id,
                source: "claude_hook",
                event: Some("Notification"),
                notification_type: Some("permission_prompt"),
                native_session_id: "native-session",
                status: "waiting_for_input",
                generation: Some("prompt-generation"),
                observed_at: Some("2026-10-03T12:00:00.000000Z"),
                cwd: None,
                token: Some("test-token"),
            })
            .unwrap();

        assert!(state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .unwrap()
            .pending_work_signal
            .is_none());
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
        authority.remove(id);
    }

    #[test]
    fn peon_cannot_restore_retired_prompt_identity_during_reset() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "peon-retired-prompt-identity";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: None,
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", "generation", Some("retired-native"));
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert!(authority.acknowledge_reset(id).is_some());
        assert!(authority.complete_reset(id).is_some());

        let inference = peon::PeonInference {
            observed_status: None,
            phase: None,
            summary: Some("Old retained output".into()),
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
            harness_session_id: Some("retired-native".into()),
            prompt_suggestion: None,
            workflow_observations: Vec::new(),
        };
        let result = SessionApplication::new(state.clone()).persist_peon_observation_for_test(
            id,
            Some(&inference),
            None,
            Some("Old retained output"),
            "later",
        );

        assert!(result.inference_persisted);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .resume
                .and_then(|resume| resume.harness_session_id),
            None
        );
        authority.remove(id);
    }

    #[tokio::test]
    async fn reset_retry_does_not_retire_a_replacement_runtime_identity() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "reset-retry-replaced-runtime";
        write_alive_session(&state, root.path(), id);
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut metadata = store.read_session(id).unwrap();
            metadata.harness = "claude-code".into();
            metadata.resume = Some(harness::ResumeMemory {
                state: harness::ResumeState::Available,
                preferred_strategy: harness::ResumeStrategy::Exact,
                harness_session_id: Some("current-native".into()),
                latest_fallback: false,
                last_seen_at: None,
            });
            store.write_session(&metadata);
        }
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, root.path()));
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(id, "claude-code", "old-generation", Some("current-native"));
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert!(authority.acknowledge_reset(id).is_some());
        SessionApplication::new(state.clone()).schedule_prompt_identity_reset_retry(id);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime =
            crate::runtime::session_runtime::SessionRuntime::detached_test();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let native_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume
            .unwrap()
            .harness_session_id;
        authority.remove(id);
        assert_eq!(native_id.as_deref(), Some("current-native"));
    }

    #[tokio::test]
    async fn reset_retry_clears_stale_tuple_pending_before_replaying_queued_prompt() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "prompt-reset-retry-stale-clear";
        let mut metadata = crate::test_support::test_session_metadata(
            id,
            "Claude prompt reset",
            &root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.harness = "claude-code".into();
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
        metadata.metadata_source = "claude_hook".into();
        metadata.observed_status = Some("working".into());
        metadata.attention = Some("working".into());
        metadata.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("old-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("claude_hook".into());
        handle.info.resume = metadata.resume.clone();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            id,
            "claude-code",
            "reset-retry-stale-clear-generation",
            Some("old-native"),
        );
        assert!(authority.activate(
            id,
            "claude-code",
            "reset-retry-stale-clear-generation",
            "old-native"
        ));
        assert!(authority.reserve_reset(id, "claude-code", "/clear"));
        assert_eq!(
            authority.register_native_id(
                id,
                "claude-code",
                "reset-retry-stale-clear-generation",
                "replacement-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        assert!(authority.queue_prompt_wait(
            id,
            "claude-code",
            "reset-retry-stale-clear-generation",
            "replacement-native",
            "permission_prompt",
            None,
            1,
            0,
            None,
        ));
        assert!(authority.acknowledge_reset(id).is_some());

        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        let application = SessionApplication::new(state.clone());
        application.commit_prompt_identity_reset(id);
        assert!(authority.identity_reset_pending(id));
        assert!(
            state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .unwrap()
                .runtime
                .prompt_tuple_clear_pending
        );

        tokio::time::sleep(std::time::Duration::from_millis(7_000)).await;
        assert!(authority.identity_reset_pending(id));
        assert!(!authority.is_active(id));
        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(7), async {
            loop {
                if !authority.identity_reset_pending(id) && authority.is_active(id) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("reset retry persists the replacement identity and queued prompt");

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert!(
            !state
                .sessions
                .lock()
                .unwrap()
                .get(id)
                .unwrap()
                .runtime
                .prompt_tuple_clear_pending,
            "successful reset retry must consume its stale tuple-clear marker"
        );

        application.persist_peon_observation_for_test(id, None, None, None, "later");
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        authority.remove(id);
    }
    #[tokio::test]
    async fn recommendation_handoff_checks_admission_after_waiting_for_terminal_capacity() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let session_id = "handoff-capacity-target";
        write_alive_session(&state, root.path(), session_id);
        let mut handle = attention_test_handle(session_id, root.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let identity = runtime.identity();
        let tx = runtime.control_tx.clone();
        handle.runtime = runtime;
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.into(), handle);
        let capacity = tx.capacity();
        for _ in 0..capacity {
            tx.try_send(crate::runtime::session_runtime::RuntimeCommand::Input {
                data: "existing input".into(),
                accepted: None,
            })
            .unwrap();
        }
        let allowed = std::sync::Arc::new(AtomicBool::new(true));
        let approved = allowed.clone();
        let task_state = state.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let mut task = tokio::spawn(async move {
            started_tx.send(()).unwrap();
            crate::runtime::terminal_runtime::submit_approved_input_to_runtime_with_admission(
                &task_state,
                session_id,
                &identity,
                &tx,
                "assessment prompt".into(),
                move |send| {
                    if approved.load(Ordering::SeqCst) {
                        send()
                    } else {
                        Err(())
                    }
                },
            )
            .await
        });
        started_rx.await.unwrap();
        tokio::task::yield_now().await;
        allowed.store(false, Ordering::SeqCst);
        for _ in 0..capacity {
            control_rx.recv().await.unwrap();
        }
        tokio::select! {
            result = &mut task => assert!(result.unwrap().is_err()),
            command = control_rx.recv() => { task.abort(); panic!("invalidated assessment reached terminal: {}", command.is_some()); },
        }
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events(session_id)
            .iter()
            .all(|event| event.event_type != "taskmaster_fix_requested"));
    }
    #[tokio::test]
    async fn requested_exact_resume_never_falls_back_to_an_available_folder() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "explicit-exact-without-id";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: None,
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let result = SessionApplication::new(state.clone())
            .resume_session(id, Some(harness::ResumeStrategy::Exact), None)
            .await;
        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_NO_CAPTURED_ID
            ))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .lifecycle_phase,
            "ended"
        );
    }

    #[tokio::test]
    async fn archived_session_is_rejected_before_resume_with_archived_reason() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "archived-opencode-resume";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Archived Resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("ses_archived".into()),
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&meta);
            ws.metadata
                .organization
                .write(
                    id,
                    &meta.created_at,
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }
        let result = SessionApplication::new(state.clone())
            .resume_session(id, Some(harness::ResumeStrategy::Exact), None)
            .await;
        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_SESSION_ARCHIVED
            ))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[tokio::test]
    async fn pending_organization_action_returns_pending_reason_without_archived_reason() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "pending-org-action-resume";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Pending Org Action",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("ses_pending".into()),
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        let reservation = {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&meta);
            ws.metadata.organization.reserve(id).unwrap()
        };
        let result = SessionApplication::new(state.clone())
            .resume_session(id, Some(harness::ResumeStrategy::Exact), None)
            .await;
        drop(reservation);
        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_SESSION_ACTION_PENDING
            ))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[tokio::test]
    async fn codex_identity_change_during_preflight_returns_changed_reason() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "codex-preflight-identity-change";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Codex Preflight Change",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "codex".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("thread-before".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let (probed, release) = pause_resume_after_native_probe(id);
        let task = tokio::spawn({
            let state = state.clone();
            async move {
                SessionApplication::new(state)
                    .resume_session(id, Some(harness::ResumeStrategy::Exact), None)
                    .await
            }
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), probed)
            .await
            .expect("resume reaches the Codex native probe")
            .expect("probe gate remains installed");

        meta.resume.as_mut().unwrap().harness_session_id = Some("thread-after".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        release.send(()).expect("resume waits at the probe gate");

        let result = tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .expect("resume returns after the probe gate")
            .expect("resume task does not panic");
        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_SESSION_CHANGED
            ))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }

    #[tokio::test]
    async fn blank_native_session_id_is_rejected_without_fallback() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());

        let opencode_id = "opencode-blank-id";
        let mut opencode_meta = crate::test_support::test_session_metadata(
            opencode_id,
            "Blank OpenCode",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        opencode_meta.harness = "opencode".into();
        opencode_meta.lifecycle_phase = "ended".into();
        opencode_meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("   ".into()),
            latest_fallback: true,
            last_seen_at: None,
        });

        let codex_id = "codex-blank-id";
        let mut codex_meta = crate::test_support::test_session_metadata(
            codex_id,
            "Blank Codex",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        codex_meta.harness = "codex".into();
        codex_meta.lifecycle_phase = "ended".into();
        codex_meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("\t ".into()),
            latest_fallback: false,
            last_seen_at: None,
        });
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&opencode_meta);
            ws.metadata.write_session(&codex_meta);
        }

        let app = SessionApplication::new(state.clone());
        assert!(matches!(
            app.resume_session(opencode_id, Some(harness::ResumeStrategy::Exact), None)
                .await,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_NO_CAPTURED_ID
            ))
        ));
        assert!(matches!(
            app.resume_session(codex_id, Some(harness::ResumeStrategy::Exact), None)
                .await,
            Err(SessionError::BadRequest(
                crate::resume_diagnostics::REASON_CODEX_NO_CAPTURED_ID
            ))
        ));
        assert!(matches!(
            app.resume_session(codex_id, None, None).await,
            Err(SessionError::BadRequest(
                crate::resume_diagnostics::REASON_CODEX_NO_CAPTURED_ID
            ))
        ));
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn explicit_unsupported_strategy_is_rejected_with_capability_reason_without_fallback() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let id = "claude-unsupported-repo";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Claude Resume",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "claude-code".into();
        meta.lifecycle_phase = "ended".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-session-123".into()),
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let result = SessionApplication::new(state.clone())
            .resume_session(id, Some(harness::ResumeStrategy::LatestRepo), None)
            .await;
        assert!(matches!(
            result,
            Err(SessionError::ConflictWithMessage(
                crate::resume_diagnostics::REASON_UNSUPPORTED_LATEST_REPO
            ))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(id));
    }
}

#[cfg(test)]
#[path = "session_application/evaluation_close_tests.rs"]
pub(crate) mod evaluation_close_tests;
