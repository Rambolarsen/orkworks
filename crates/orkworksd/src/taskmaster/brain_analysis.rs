//! Read-only CLI Brain analysis runner and background trigger (#3045 / ADR 0133).

use super::brain_analysis_store::{
    validate_and_score, validate_focused_output, BackgroundUsageStore, BrainAnalysisFile,
    BrainAnalysisRunRecord, BrainAnalysisRunState, BrainAnalysisSnapshot, BrainAnalysisStore,
    DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY, MAX_EVIDENCE_PATHS, MAX_EVIDENCE_PATH_BYTES,
    MAX_EXPECTED_BENEFIT_CHARS, MAX_NEXT_STEP_CHARS, MAX_PROPOSED_IMPROVEMENT_CHARS,
    MAX_RATIONALE_CHARS, MAX_REC_SUMMARY_CHARS, MAX_SUMMARY_CHARS, MAX_TITLE_CHARS,
    MAX_VERIFICATION_HINT_CHARS,
};
use super::knowledge::{KnowledgeBundle, KnowledgePage};
use super::readiness_rubric::{ReadinessRubric, RubricConcept, CONCEPT_IDS};
use super::runtime::TaskmasterRuntime;
use crate::privacy_authority::{
    inspect_brain_privacy_status, prepare_brain_admission, Purpose, TaskmasterAdmissionReceipt,
    TaskmasterPrivacyBlockReason,
};
use crate::providers::native_inference::NativeProfile;
use crate::workflow_observations::WorkflowObservation;
use crate::workspace_runtime::WorkspaceLease;
use crate::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, Weak,
};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows_candidate;

#[cfg(all(
    windows,
    target_arch = "x86_64",
    feature = "windows-brain-qualification"
))]
pub(crate) use windows_candidate::{
    registered_fixture_binding, registered_fixture_enabled, run_packaged_child,
    start_packaged_fixture,
};

// Enabling this release gate requires a separate owner decision and evidence.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
const REGISTERED_WINDOWS_NATIVE_OWNER_ENABLED: bool = false;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn requires_registered_owner(enabled: bool, before: bool, admitted: bool) -> bool {
    enabled && (before || admitted)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn registered_owner_enabled() -> bool {
    #[cfg(feature = "windows-brain-qualification")]
    if registered_fixture_enabled() {
        return true;
    }
    REGISTERED_WINDOWS_NATIVE_OWNER_ENABLED
}

#[cfg(test)]
mod registered_owner_policy_tests {
    use super::*;

    #[test]
    fn requires_native_owner_for_either_registered_selection_only_when_enabled() {
        assert!(!REGISTERED_WINDOWS_NATIVE_OWNER_ENABLED);
        assert!(!requires_registered_owner(false, true, true));
        assert!(!requires_registered_owner(true, false, false));
        assert!(requires_registered_owner(true, true, false));
        assert!(requires_registered_owner(true, false, true));
        assert!(requires_registered_owner(true, true, true));
    }
}

const DEFAULT_ANALYSIS_TIMEOUT: Duration = Duration::from_secs(180);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const BACKGROUND_COOLDOWN_MINUTES: i64 = 60;
pub(crate) const EMBEDDED_BRAIN_PAGE_BUDGET_BYTES: usize = 150 * 1024;
pub(crate) const MAX_PROMPT_OBSERVATIONS: usize = 10;
pub(crate) const MAX_OBSERVATION_DESCRIPTION_CHARS: usize = 240;
pub(crate) const MAX_OBSERVATION_EVIDENCE_CHARS: usize = 300;
const MAX_CLI_STDOUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_CLI_STDERR_BYTES: usize = 256 * 1024;
const UNSUPPORTED_PROVIDER_REASON: &str = "Brain analysis requires Codex or Claude Code";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisStatusResponse {
    pub workspace_path: Option<String>,
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    pub background_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_privacy_blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<BrainAnalysisRunRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_snapshot: Option<BrainAnalysisSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_snapshot: Option<BrainAnalysisSnapshot>,
    #[serde(default)]
    pub snapshots: Vec<BrainAnalysisSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisAdmission {
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ObservedBackgroundInput {
    git_head: Option<String>,
    bundle_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BackgroundTriggerOutcome {
    Started {
        git_head: Option<String>,
        bundle_version: String,
    },
    UpToDate {
        git_head: Option<String>,
        bundle_version: String,
    },
    Blocked,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisCancelResponse {
    pub cancelled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

struct ActiveRunControl {
    cancelled: bool,
    finalized: bool,
    child_pid: Option<u32>,
    #[cfg(windows)]
    process_job: Option<Arc<crate::process_job::ProcessJob>>,
}

struct ActiveRun {
    run: BrainAnalysisRunRecord,
    workspace_path: PathBuf,
    workspace_instance_id: u64,
    metadata_root: PathBuf,
    lease: Option<Weak<WorkspaceLease>>,
    control: Mutex<ActiveRunControl>,
    cancel_tx: tokio::sync::watch::Sender<bool>,
    finished: (Mutex<bool>, std::sync::Condvar),
}

impl ActiveRun {
    fn new(
        run: BrainAnalysisRunRecord,
        workspace_path: PathBuf,
        workspace_instance_id: u64,
        metadata_root: PathBuf,
        lease: Option<Weak<WorkspaceLease>>,
    ) -> Self {
        let (cancel_tx, _) = tokio::sync::watch::channel(false);
        Self {
            run,
            workspace_path,
            workspace_instance_id,
            metadata_root,
            lease,
            control: Mutex::new(ActiveRunControl {
                cancelled: false,
                finalized: false,
                child_pid: None,
                #[cfg(windows)]
                process_job: None,
            }),
            cancel_tx,
            finished: (Mutex::new(false), std::sync::Condvar::new()),
        }
    }

    fn matches_workspace(&self, workspace: Option<&crate::WorkspaceState>) -> bool {
        workspace.is_some_and(|workspace| {
            workspace.path == self.workspace_path
                && workspace.workflow_observations.instance_id() == self.workspace_instance_id
                && workspace.metadata.root_path() == self.metadata_root
                && match (&self.lease, &workspace.lease) {
                    (Some(expected), Some(selected)) => {
                        std::ptr::eq(expected.as_ptr(), Arc::as_ptr(selected))
                    }
                    // Legacy unit fixtures can construct a workspace without a lease.
                    (None, None) => cfg!(test),
                    _ => false,
                }
        })
    }

    fn subscribe_cancel(&self) -> tokio::sync::watch::Receiver<bool> {
        self.cancel_tx.subscribe()
    }

    fn is_cancelled(&self) -> bool {
        self.control
            .lock()
            .map(|guard| guard.cancelled)
            .unwrap_or(true)
    }

    fn mark_finished(&self) {
        let (lock, cvar) = &self.finished;
        let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *done = true;
        cvar.notify_all();
    }

    fn wait_finished(&self, timeout: Duration) {
        let (lock, cvar) = &self.finished;
        let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let deadline = std::time::Instant::now() + timeout;
        while !*done {
            let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let (guard, result) = cvar
                .wait_timeout(done, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            done = guard;
            if result.timed_out() {
                break;
            }
        }
    }
}

fn terminate_active_run_locked(
    control: &mut ActiveRunControl,
    cancel_tx: &tokio::sync::watch::Sender<bool>,
) {
    control.cancelled = true;
    control.finalized = true;
    let pid = control.child_pid;
    #[cfg(windows)]
    let process_job = control.process_job.take();
    cancel_tx.send_replace(true);
    #[cfg(windows)]
    if let Some(job) = process_job {
        let _ = job.terminate();
    }
    if let Some(pid) = pid {
        terminate_process_group(pid);
    }
}

pub(crate) struct ResolvedConfig {
    pub(crate) profile: NativeProfile,
    pub(crate) model: String,
    pub(crate) reasoning_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedCliExecutable {
    invocation_path: PathBuf,
    canonical_path: PathBuf,
    #[cfg(all(windows, target_arch = "x86_64"))]
    registered_codex: Option<crate::providers::native_inference::RegisteredCodexBinding>,
}

impl ResolvedCliExecutable {
    pub(crate) fn from_path(invocation_path: PathBuf) -> Result<Self, String> {
        if !invocation_path.is_absolute() {
            return Err("Brain analysis CLI executable path must be absolute".into());
        }
        let canonical_path = invocation_path
            .canonicalize()
            .map_err(|_| "Brain analysis CLI executable could not be resolved".to_string())?;
        let meta = canonical_path
            .metadata()
            .map_err(|_| "Brain analysis CLI executable metadata unavailable".to_string())?;
        if !meta.is_file() {
            return Err("Brain analysis CLI executable is not a regular file".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return Err("Brain analysis CLI executable is not executable".into());
            }
        }
        if invocation_path.to_str().is_none() || canonical_path.to_str().is_none() {
            return Err("Brain analysis CLI executable path is not valid UTF-8".into());
        }
        Ok(Self {
            invocation_path,
            canonical_path,
            #[cfg(all(windows, target_arch = "x86_64"))]
            registered_codex: None,
        })
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn from_registered_codex(
        binding: crate::providers::native_inference::RegisteredCodexBinding,
    ) -> Self {
        let program = binding.program().to_path_buf();
        Self {
            invocation_path: program.clone(),
            canonical_path: program,
            registered_codex: Some(binding),
        }
    }

    pub(crate) fn invocation_path(&self) -> &Path {
        &self.invocation_path
    }

    pub(crate) fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    pub(crate) fn registered_codex_identity(&self) -> Option<&str> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            self.registered_codex
                .as_ref()
                .map(crate::providers::native_inference::RegisteredCodexBinding::identity)
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            None
        }
    }

    /// Executable path formatted for `std::process::Command::new`: preserves
    /// `invocation_path` so symlinked dispatchers (e.g. `mise`) and shebang
    /// shims receive their configured name in `argv[0]`/`$0`, while stripping
    /// safe Windows `\\?\` verbatim prefixes on non-registered paths.
    pub(crate) fn launch_executable(&self) -> PathBuf {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.registered_codex.is_some() {
            return self.invocation_path.clone();
        }
        #[cfg(windows)]
        if let Some(raw) = self.invocation_path.to_str() {
            return PathBuf::from(crate::image_context::windows_launch_program_path(raw));
        }
        self.invocation_path.clone()
    }

    pub(crate) fn is_current(&self) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(binding) = &self.registered_codex {
            return binding.is_current();
        }
        true
    }
}

const MAX_FOCUS_EXISTING_RECS: usize = 20;
const MAX_FOCUS_EXISTING_TITLE_CHARS: usize = 160;
const MAX_FOCUS_EXISTING_SUMMARY_CHARS: usize = 240;

#[derive(Clone, Debug)]
struct FocusTarget {
    snapshot_id: String,
    concept_id: String,
    maturity: Option<u8>,
    rationale: String,
    next_step: String,
    evidence_paths: Vec<String>,
    existing_recommendations: Vec<(String, String)>,
}

struct WorkspaceCapture {
    workspace_key: String,
    workspace_path: PathBuf,
    workspace_id: String,
    workspace_instance_id: u64,
    metadata_root: PathBuf,
    lease: Option<Weak<WorkspaceLease>>,
    recommendation_store: super::store::RecommendationStore,
    observations: Vec<WorkflowObservation>,
}

struct RunTempFiles {
    temp_dir: Option<tempfile::TempDir>,
    readonly_files: Vec<PathBuf>,
}

impl Drop for RunTempFiles {
    fn drop(&mut self) {
        for path in &self.readonly_files {
            if let Ok(metadata) = fs::metadata(path) {
                let mut perms = metadata.permissions();
                if perms.readonly() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        perms.set_mode(0o600);
                    }
                    #[cfg(not(unix))]
                    {
                        perms.set_readonly(false);
                    }
                    let _ = fs::set_permissions(path, perms);
                }
            }
        }
        let _ = self.temp_dir.take();
    }
}

struct PreparedCliInvocation {
    command: Command,
    prompt: String,
    #[cfg(test)]
    brain_dir: Option<PathBuf>,
    _temp_files: RunTempFiles,
}

// A process-local run-side lane, not a full expiry admission. Only synthetic
// fixtures mint it until worker settlement, graph and account custody qualify.
struct RetentionRunLane {
    workspace_path: PathBuf,
    metadata_root: PathBuf,
}

#[cfg(any(
    test,
    all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    )
))]
pub(crate) struct WorkspaceAdoption {
    path: PathBuf,
    metadata_root: PathBuf,
}

#[cfg(any(
    test,
    all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    )
))]
impl WorkspaceAdoption {
    fn matches(&self, path: &Path, root: &Path) -> bool {
        self.path == path || self.metadata_root == root
    }
}

#[derive(Default)]
struct RunRegistry {
    preview_generation: u64,
    active: HashMap<String, Arc<ActiveRun>>,
    in_flight: Vec<Arc<ActiveRun>>,
    retention_lane: Weak<RetentionRunLane>,
    #[cfg(any(
        test,
        all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        )
    ))]
    closing: bool,
    #[cfg(any(
        test,
        all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        )
    ))]
    adoptions: Vec<Weak<WorkspaceAdoption>>,
}

impl RunRegistry {
    #[cfg(any(
        test,
        all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        )
    ))]
    fn lifecycle_blocks_run(&self, path: &Path, root: &Path) -> bool {
        self.closing
            || self
                .adoptions
                .iter()
                .filter_map(Weak::upgrade)
                .any(|hold| hold.matches(path, root))
    }

    fn has_unsettled_run(&self, path: &Path, root: &Path) -> bool {
        self.active
            .values()
            .chain(self.in_flight.iter())
            .any(|run| run.workspace_path == path || run.metadata_root == root)
    }

    fn retention_lane_matches(&self, path: &Path, root: &Path) -> bool {
        self.retention_lane
            .upgrade()
            .is_some_and(|lane| lane.workspace_path == path || lane.metadata_root == root)
    }
}

#[derive(Default)]
pub(crate) struct BrainAnalysisManager {
    runs: Mutex<RunRegistry>,
    preview_in_flight: Arc<AtomicBool>,
    observed_background_inputs: Mutex<HashMap<String, ObservedBackgroundInput>>,
    #[cfg(test)]
    test_knowledge_key: Mutex<Option<String>>,
    #[cfg(test)]
    test_executables: Mutex<HashMap<String, PathBuf>>,
    #[cfg(test)]
    test_timeout: Mutex<Option<Duration>>,
    #[cfg(test)]
    test_run_observer: Mutex<Option<TestRunObserver>>,
    #[cfg(all(test, windows, target_arch = "x86_64"))]
    test_candidate_route: Mutex<Option<windows_candidate::FixtureLaunch>>,
    #[cfg(all(test, windows, target_arch = "x86_64"))]
    test_candidate_executable: Mutex<Option<ResolvedCliExecutable>>,
    #[cfg(all(test, unix))]
    test_spawn_observer: Mutex<Option<TestNativeSpawnObserver>>,
}

#[cfg(test)]
mod lifecycle_admission_tests {
    use super::*;

    fn reserve(
        manager: &BrainAnalysisManager,
        path: &str,
        root: &str,
    ) -> Option<Arc<WorkspaceAdoption>> {
        manager
            .reserve_workspace_adoption(Path::new(path), Path::new(root))
            .ok()
    }

    #[test]
    fn adoption_blocks_matching_run_until_reservation_leaves() {
        let manager = BrainAnalysisManager::new();
        let hold = reserve(&manager, "workspace-a", "metadata-a").unwrap();
        let registry = manager.runs.lock().unwrap();
        assert!(registry.lifecycle_blocks_run(Path::new("workspace-a"), Path::new("other")));
        assert!(registry.lifecycle_blocks_run(Path::new("other"), Path::new("metadata-a")));
        assert!(!registry.lifecycle_blocks_run(Path::new("other"), Path::new("other")));
        drop(registry);
        drop(hold);
        assert!(!manager
            .runs
            .lock()
            .unwrap()
            .lifecycle_blocks_run(Path::new("workspace-a"), Path::new("metadata-a")));
    }

    #[test]
    fn closing_admission_refuses_both_new_work_and_waits_for_adoption() {
        let manager = BrainAnalysisManager::new();
        let hold = reserve(&manager, "workspace-a", "metadata-a").unwrap();
        assert!(!manager.poll_lifecycle_shutdown().unwrap());
        assert!(reserve(&manager, "workspace-b", "metadata-b").is_none());
        assert!(manager
            .runs
            .lock()
            .unwrap()
            .lifecycle_blocks_run(Path::new("workspace-b"), Path::new("metadata-b")));
        drop(hold);
        assert!(manager.poll_lifecycle_shutdown().unwrap());
    }
}

#[cfg(test)]
struct TestRunObserver {
    task: tokio::sync::oneshot::Sender<tokio::task::JoinHandle<()>>,
    publication: Option<TestPublicationPause>,
}

#[cfg(test)]
struct TestPublicationPause {
    started: tokio::sync::oneshot::Sender<()>,
    resume: std::sync::mpsc::Receiver<()>,
    settled: tokio::sync::oneshot::Sender<()>,
}

#[cfg(all(test, unix))]
pub(crate) struct TestSpawnPause<T> {
    pub(crate) reached: tokio::sync::oneshot::Sender<T>,
    pub(crate) resume: std::sync::mpsc::Receiver<()>,
}

#[cfg(all(test, unix))]
impl<T> TestSpawnPause<T> {
    fn pause(self, observation: T) {
        let _ = self.reached.send(observation);
        let _ = self.resume.recv_timeout(Duration::from_secs(20));
    }
}

#[cfg(all(test, unix))]
pub(crate) struct TestNativeSpawnObserver {
    pub(crate) before: TestSpawnPause<()>,
    pub(crate) after: TestSpawnPause<Result<Option<u32>, TaskmasterPrivacyBlockReason>>,
    pub(crate) cleaned: tokio::sync::oneshot::Sender<std::io::Result<()>>,
}

pub(crate) struct RetentionPreviewPermit(Arc<AtomicBool>);
impl Drop for RetentionPreviewPermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct AdmittedRunInputs {
    workspace: WorkspaceCapture,
    focus_target: Option<FocusTarget>,
    config: ResolvedConfig,
    executable: ResolvedCliExecutable,
    bundle: KnowledgeBundle,
    rubric: ReadinessRubric,
    privacy_admission: Option<TaskmasterAdmissionReceipt>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    preflight_binding: Option<crate::providers::native_inference::RegisteredCodexBinding>,
}

fn resolve_admitted_config_and_executable(
    privacy_admission: Option<&TaskmasterAdmissionReceipt>,
    config: ResolvedConfig,
    executable: ResolvedCliExecutable,
    purpose: Purpose,
) -> Result<(ResolvedConfig, ResolvedCliExecutable), BrainAnalysisAdmission> {
    let Some(receipt) = privacy_admission else {
        return Ok((config, executable));
    };
    receipt
        .resolved_cli_config_and_executable()
        .ok_or_else(|| privacy_blocked(TaskmasterPrivacyBlockReason::ChangedRouteOrScope, purpose))
}

fn check_registry_admission_available(
    registry: &RunRegistry,
    workspace: &WorkspaceCapture,
) -> Result<(), BrainAnalysisAdmission> {
    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    if registry.lifecycle_blocks_run(&workspace.workspace_path, &workspace.metadata_root) {
        return Err(unavailable("Brain lifecycle admission is unavailable"));
    }
    // A reserved lane refuses admission before any report or usage
    // effect. No production caller can mint a lane in this slice.
    if registry.retention_lane_matches(&workspace.workspace_path, &workspace.metadata_root) {
        return Err(unavailable("Brain report custody is temporarily busy"));
    }
    if let Some(existing) = registry.active.get(&workspace.workspace_key) {
        return Err(BrainAnalysisAdmission {
            outcome: "already_running".into(),
            run_id: Some(existing.run.id.clone()),
            reason: Some("Brain analysis is already running for this workspace".into()),
            blocked_reason: None,
        });
    }
    if let Some(draining) = registry.in_flight.iter().find(|entry| {
        workspace_key(&entry.workspace_path) == workspace.workspace_key
            && entry.workspace_instance_id != workspace.workspace_instance_id
    }) {
        return Err(BrainAnalysisAdmission {
            outcome: "already_running".into(),
            run_id: Some(draining.run.id.clone()),
            reason: Some("Previous Brain analysis for this workspace is shutting down".into()),
            blocked_reason: None,
        });
    }
    Ok(())
}

type AdmissionRejection = Box<(BrainAnalysisAdmission, BackgroundTriggerOutcome)>;

fn reserve_background_run_slot(
    store: &BrainAnalysisStore,
    runtime_root: &Path,
    today_utc: &str,
    git_head: &Option<String>,
    bundle_version: &str,
) -> Result<(), AdmissionRejection> {
    let stored = store.load().unwrap_or_default();
    if let Err(rejection) =
        evaluate_workspace_background_guardrails(&stored, git_head.as_deref(), bundle_version)
    {
        return Err(Box::new(match rejection {
            BackgroundGuardrailRejection::Unchanged(reason) => (
                unavailable(reason),
                BackgroundTriggerOutcome::UpToDate {
                    git_head: git_head.clone(),
                    bundle_version: bundle_version.to_string(),
                },
            ),
            BackgroundGuardrailRejection::Cooldown(reason) => {
                (unavailable(reason), BackgroundTriggerOutcome::Blocked)
            }
        }));
    }

    match BackgroundUsageStore::open(runtime_root)
        .try_reserve_background_run(today_utc, DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY)
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(Box::new((
            unavailable("Daily background Brain analysis limit reached"),
            BackgroundTriggerOutcome::Blocked,
        ))),
        Err(error) => Err(Box::new((
            unavailable(format!("Background usage budget unavailable: {error}")),
            BackgroundTriggerOutcome::Blocked,
        ))),
    }
}

impl BrainAnalysisManager {
    #[cfg(any(
        test,
        all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        )
    ))]
    pub(crate) fn reserve_workspace_adoption(
        &self,
        path: &Path,
        root: &Path,
    ) -> Result<Arc<WorkspaceAdoption>, crate::session_application::SessionError> {
        use crate::session_application::SessionError;
        let mut registry = self.runs.try_lock().map_err(|_| SessionError::Conflict)?;
        if registry.lifecycle_blocks_run(path, root) || registry.has_unsettled_run(path, root) {
            return Err(SessionError::Conflict);
        }
        let hold = Arc::new(WorkspaceAdoption {
            path: path.to_path_buf(),
            metadata_root: root.to_path_buf(),
        });
        registry.adoptions.retain(|entry| entry.strong_count() > 0);
        registry.adoptions.push(Arc::downgrade(&hold));
        Ok(hold)
    }

    #[cfg(any(
        test,
        all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        )
    ))]
    pub(crate) fn poll_lifecycle_shutdown(&self) -> std::io::Result<bool> {
        let outstanding = {
            let mut registry = match self.runs.try_lock() {
                Ok(registry) => registry,
                Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
                Err(_) => {
                    return Err(std::io::Error::other(
                        "Brain lifecycle registry unavailable",
                    ))
                }
            };
            registry.closing = true;
            registry.adoptions.retain(|entry| entry.strong_count() > 0);
            if registry.in_flight.is_empty()
                && registry.active.is_empty()
                && registry.adoptions.is_empty()
            {
                return Ok(true);
            }
            registry.in_flight.clone()
        };
        for run in outstanding {
            // A publisher may still hold run control. Never wait for it under
            // the shutdown request's deadline or while holding the registry.
            if let Ok(mut control) = run.control.try_lock() {
                if !control.cancelled {
                    terminate_active_run_locked(&mut control, &run.cancel_tx);
                }
            }
        }
        Ok(false)
    }

    /// Admission is memory-only; a timed-out HTTP caller cannot release a live worker's slot.
    pub(crate) fn try_retention_preview(&self) -> Option<RetentionPreviewPermit> {
        self.preview_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(RetentionPreviewPermit(self.preview_in_flight.clone()))
    }

    /// Never wait under workspace or store locks, and do not perform IO while inspecting this registry.
    pub(crate) fn retention_preview_generation(&self, path: &Path, root: &Path) -> Option<u64> {
        let registry = self.runs.try_lock().ok()?;
        (!registry.has_unsettled_run(path, root) && registry.preview_generation != u64::MAX)
            .then_some(registry.preview_generation)
    }

    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn observe_native_spawn(
        &self,
        observer: TestNativeSpawnObserver,
    ) -> tokio::sync::oneshot::Receiver<tokio::task::JoinHandle<()>> {
        let (task, submitted) = tokio::sync::oneshot::channel();
        *self.test_run_observer.lock().unwrap() = Some(TestRunObserver {
            task,
            publication: None,
        });
        *self.test_spawn_observer.lock().unwrap() = Some(observer);
        submitted
    }

    #[cfg(test)]
    pub(crate) fn set_test_knowledge_key(&self, key: Option<String>) {
        *self.test_knowledge_key.lock().unwrap() = key;
    }

    #[cfg(test)]
    pub(crate) fn set_test_executable(&self, provider_id: &str, executable: PathBuf) {
        self.test_executables
            .lock()
            .unwrap()
            .insert(provider_id.to_string(), executable);
    }

    #[cfg(test)]
    pub(crate) fn set_test_timeout(&self, timeout: Option<Duration>) {
        *self.test_timeout.lock().unwrap() = timeout;
    }

    fn open_runtime(&self, runtime_root: &Path) -> TaskmasterRuntime {
        #[cfg(test)]
        if let Some(key) = self.test_knowledge_key.lock().unwrap().clone() {
            return TaskmasterRuntime::open_with_test_key(runtime_root.to_path_buf(), &key);
        }
        TaskmasterRuntime::open(runtime_root.to_path_buf())
    }

    fn timeout(&self) -> Duration {
        #[cfg(test)]
        if let Some(timeout) = *self.test_timeout.lock().unwrap() {
            return timeout;
        }
        DEFAULT_ANALYSIS_TIMEOUT
    }

    pub(crate) fn resolve_executable(
        &self,
        profile: NativeProfile,
    ) -> Result<ResolvedCliExecutable, String> {
        #[cfg(all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        ))]
        if registered_fixture_enabled() {
            return windows_candidate::registered_fixture_selection(profile);
        }
        #[cfg(all(
            windows,
            target_arch = "x86_64",
            feature = "windows-brain-qualification"
        ))]
        if windows_candidate::inherited_fixture_enabled() {
            return windows_candidate::inherited_fixture_selection(profile);
        }
        #[cfg(all(test, windows, target_arch = "x86_64"))]
        if profile == NativeProfile::Codex {
            if let Some(executable) = self.test_candidate_executable.lock().unwrap().clone() {
                return Ok(executable);
            }
        }
        #[cfg(test)]
        if let Some(path) = self.test_executables.lock().unwrap().get(profile.id()) {
            return ResolvedCliExecutable::from_path(path.clone());
        }
        resolve_cli_executable(profile)
    }

    pub(crate) fn status(
        &self,
        state: &AppState,
        runtime_root: &Path,
    ) -> BrainAnalysisStatusResponse {
        let runtime = self.open_runtime(runtime_root);
        let background_enabled = runtime.is_background_brain_analysis_enabled();
        let workspace_info = {
            state.workspace.lock().ok().and_then(|guard| {
                guard.as_ref().map(|workspace| {
                    (
                        workspace_key(&workspace.path),
                        workspace.path.display().to_string(),
                        workspace.metadata.root_path(),
                        workspace.workflow_observations.instance_id(),
                    )
                })
            })
        };

        let settings = runtime.status(None).settings;
        let selection_result = resolve_brain_config(state, settings.selection.as_ref());
        let (configured, provider, model, reasoning_effort, config_error, executable_error) =
            match selection_result {
                Ok(config) => {
                    let exec_err = self.resolve_executable(config.profile).err();
                    (
                        true,
                        Some(config.profile.id().to_string()),
                        Some(config.model),
                        config.reasoning_effort,
                        None,
                        exec_err,
                    )
                }
                Err(reason) => (false, None, None, None, Some(reason), None),
            };

        let knowledge_result = load_verified_bundle_and_rubric(&runtime);
        let (bundle_version, knowledge_error) = match &knowledge_result {
            Ok((bundle, _)) => (Some(bundle.version.clone()), None),
            Err(reason) => (None, Some(reason.clone())),
        };

        let (workspace_path, stored, active_run) = match workspace_info {
            Some((key, display_path, metadata_root, instance_id)) => {
                let stored = BrainAnalysisStore::open(&metadata_root)
                    .load()
                    .unwrap_or_default();
                let active = self.runs.lock().ok().and_then(|registry| {
                    registry
                        .active
                        .get(&key)
                        .filter(|entry| entry.workspace_instance_id == instance_id)
                        .map(|entry| entry.run.clone())
                });
                (Some(display_path), stored, active)
            }
            None => (None, BrainAnalysisFile::default(), None),
        };

        let unavailable_reason = if workspace_path.is_none() {
            Some("No workspace is selected".into())
        } else if let Some(reason) = config_error {
            Some(reason)
        } else if let Some(reason) = executable_error {
            Some(reason)
        } else {
            knowledge_error
        };

        let (privacy_blocked_reason, background_privacy_blocked_reason) =
            if unavailable_reason.is_none() {
                let manual_blocked =
                    inspect_brain_privacy_status(state, &runtime, Purpose::TaskmasterManual)
                        .map(|reason| reason.code().to_string());
                let bg_blocked = if background_enabled {
                    inspect_brain_privacy_status(state, &runtime, Purpose::TaskmasterBackground)
                        .map(|reason| reason.code().to_string())
                } else {
                    None
                };
                (manual_blocked, bg_blocked)
            } else {
                (None, None)
            };

        let run = active_run.or_else(|| {
            stored.current_run.clone().map(|mut record| {
                if record.state == BrainAnalysisRunState::Running {
                    record.state = BrainAnalysisRunState::Failed;
                    record.completed_at = Some(now_iso());
                    record.error = Some("Previous Brain analysis was interrupted".into());
                }
                record
            })
        });

        let latest_snapshot = stored.latest_snapshot().cloned();
        let previous_snapshot = stored.previous_snapshot().cloned();

        BrainAnalysisStatusResponse {
            workspace_path,
            configured,
            provider,
            model,
            reasoning_effort,
            background_enabled,
            unavailable_reason,
            privacy_blocked_reason,
            background_privacy_blocked_reason,
            bundle_version,
            run,
            latest_snapshot,
            previous_snapshot,
            snapshots: stored.snapshots,
        }
    }

    pub(crate) fn trigger_manual(
        &self,
        state: Arc<AppState>,
        runtime_root: PathBuf,
    ) -> BrainAnalysisAdmission {
        self.admit_run_internal(state, runtime_root, true, None).0
    }

    pub(crate) fn trigger_focused(
        &self,
        state: Arc<AppState>,
        runtime_root: PathBuf,
        snapshot_id: String,
        concept_id: String,
    ) -> BrainAnalysisAdmission {
        self.admit_run_internal(state, runtime_root, true, Some((snapshot_id, concept_id)))
            .0
    }

    pub(crate) fn maybe_trigger_background(
        &self,
        state: Arc<AppState>,
        runtime_root: PathBuf,
    ) -> BackgroundTriggerOutcome {
        let runtime = self.open_runtime(&runtime_root);
        if !runtime.is_background_brain_analysis_enabled() {
            return BackgroundTriggerOutcome::Blocked;
        }
        self.admit_run_internal(state, runtime_root, false, None).1
    }

    pub(crate) fn notify_workspace_selected(&self, state: Arc<AppState>, runtime_root: PathBuf) {
        let runtime = self.open_runtime(&runtime_root);
        if !runtime.is_background_brain_analysis_enabled() {
            return;
        }
        let workspace_path = {
            state
                .workspace
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|ws| ws.path.clone()))
        };
        let Some(workspace_path) = workspace_path else {
            return;
        };
        let key = workspace_key(&workspace_path);
        match self.maybe_trigger_background(state, runtime_root) {
            BackgroundTriggerOutcome::Started {
                git_head,
                bundle_version,
            }
            | BackgroundTriggerOutcome::UpToDate {
                git_head,
                bundle_version,
            } => {
                if let Ok(mut observed) = self.observed_background_inputs.lock() {
                    observed.insert(
                        key,
                        ObservedBackgroundInput {
                            git_head,
                            bundle_version: Some(bundle_version),
                        },
                    );
                }
            }
            BackgroundTriggerOutcome::Blocked => {}
        }
    }

    pub(crate) fn observe_workspace_git_head(
        &self,
        state: Arc<AppState>,
        runtime_root: PathBuf,
    ) -> bool {
        let runtime = self.open_runtime(&runtime_root);
        if !runtime.is_background_brain_analysis_enabled() {
            return false;
        }
        let workspace_path = {
            state
                .workspace
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|ws| ws.path.clone()))
        };
        let Some(workspace_path) = workspace_path else {
            return false;
        };
        let key = workspace_key(&workspace_path);
        let current_input = ObservedBackgroundInput {
            git_head: read_git_head(&workspace_path),
            bundle_version: runtime
                .verified_brain_knowledge()
                .ok()
                .map(|verified| verified.bundle().version.clone()),
        };
        let already_latched = match self.observed_background_inputs.lock() {
            Ok(observed) => {
                matches!(observed.get(&key), Some(previous) if previous == &current_input)
            }
            Err(_) => return false,
        };
        if already_latched {
            return false;
        }
        match self.maybe_trigger_background(state, runtime_root) {
            BackgroundTriggerOutcome::Started {
                git_head,
                bundle_version,
            } => {
                if let Ok(mut observed) = self.observed_background_inputs.lock() {
                    observed.insert(
                        key,
                        ObservedBackgroundInput {
                            git_head,
                            bundle_version: Some(bundle_version),
                        },
                    );
                }
                true
            }
            BackgroundTriggerOutcome::UpToDate {
                git_head,
                bundle_version,
            } => {
                if let Ok(mut observed) = self.observed_background_inputs.lock() {
                    observed.insert(
                        key,
                        ObservedBackgroundInput {
                            git_head,
                            bundle_version: Some(bundle_version),
                        },
                    );
                }
                false
            }
            BackgroundTriggerOutcome::Blocked => false,
        }
    }

    pub(crate) fn cancel(
        &self,
        state: &AppState,
        workspace_path: &Path,
    ) -> BrainAnalysisCancelResponse {
        let key = workspace_key(workspace_path);
        let active = {
            let Ok(mut registry) = self.runs.lock() else {
                return BrainAnalysisCancelResponse {
                    cancelled: false,
                    run_id: None,
                };
            };
            registry.active.remove(&key)
        };
        let Some(active) = active else {
            return BrainAnalysisCancelResponse {
                cancelled: false,
                run_id: None,
            };
        };

        let mut control = active
            .control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if control.finalized {
            return BrainAnalysisCancelResponse {
                cancelled: false,
                run_id: None,
            };
        }
        terminate_active_run_locked(&mut control, &active.cancel_tx);

        if let Ok(workspace_guard) = state.workspace.lock() {
            if active.matches_workspace(workspace_guard.as_ref()) {
                let cancelled_run = BrainAnalysisRunRecord {
                    state: BrainAnalysisRunState::Cancelled,
                    completed_at: Some(now_iso()),
                    error: None,
                    blocked_reason: None,
                    snapshot_id: None,
                    ..active.run.clone()
                };
                if let Err(error) =
                    BrainAnalysisStore::open(&active.metadata_root).save_run(cancelled_run)
                {
                    tracing::warn!(error = %error, "failed to persist cancelled Brain analysis run");
                }
            }
        }
        drop(control);

        BrainAnalysisCancelResponse {
            cancelled: true,
            run_id: Some(active.run.id.clone()),
        }
    }

    pub(crate) fn cancel_and_drain(&self, workspace_path: &Path, instance_id: u64) {
        let key = workspace_key(workspace_path);
        let matching_runs: Vec<Arc<ActiveRun>> = {
            let Ok(mut registry) = self.runs.lock() else {
                return;
            };
            if registry
                .active
                .get(&key)
                .is_some_and(|entry| entry.workspace_instance_id == instance_id)
            {
                registry.active.remove(&key);
            }
            registry
                .in_flight
                .iter()
                .filter(|entry| {
                    workspace_key(&entry.workspace_path) == key
                        && entry.workspace_instance_id == instance_id
                })
                .cloned()
                .collect()
        };

        for active in &matching_runs {
            let mut control = active
                .control
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !control.cancelled {
                terminate_active_run_locked(&mut control, &active.cancel_tx);
            }
        }

        for active in &matching_runs {
            active.wait_finished(DRAIN_TIMEOUT);
        }
    }

    fn prepare_admitted_run_inputs(
        &self,
        state: &Arc<AppState>,
        runtime_root: &Path,
        is_manual: bool,
        focus_request: Option<(String, String)>,
    ) -> Result<AdmittedRunInputs, BrainAnalysisAdmission> {
        let workspace = capture_workspace(state).map_err(unavailable)?;
        let focus_target = focus_request
            .map(|(snapshot_id, concept_id)| {
                resolve_focus_target(&workspace, &snapshot_id, &concept_id)
            })
            .transpose()
            .map_err(unavailable)?;

        let runtime = self.open_runtime(runtime_root);
        if !is_manual && !runtime.is_background_brain_analysis_enabled() {
            return Err(unavailable(
                "Automatic background Brain analysis is disabled",
            ));
        }

        let settings = runtime.status(None).settings;
        let config =
            resolve_brain_config(state, settings.selection.as_ref()).map_err(unavailable)?;
        let executable = self
            .resolve_executable(config.profile)
            .map_err(unavailable)?;
        #[cfg(all(windows, target_arch = "x86_64"))]
        let preflight_binding = executable.registered_codex.clone();

        let (bundle, rubric) = load_verified_bundle_and_rubric(&runtime).map_err(unavailable)?;
        let purpose = if is_manual {
            Purpose::TaskmasterManual
        } else {
            Purpose::TaskmasterBackground
        };
        let privacy_admission = prepare_brain_admission(state, &runtime, purpose)
            .map_err(|reason| privacy_blocked(reason, purpose))?;

        // When privacy admission is active, derive `config` and `executable`
        // directly from the admitted receipt so a settings or executable change
        // between preflight and `prepare_brain_admission` cannot launch an
        // unapproved provider, model, reasoning effort, or binary.
        let (config, executable) = resolve_admitted_config_and_executable(
            privacy_admission.as_ref(),
            config,
            executable,
            purpose,
        )?;

        Ok(AdmittedRunInputs {
            workspace,
            focus_target,
            config,
            executable,
            bundle,
            rubric,
            privacy_admission,
            #[cfg(all(windows, target_arch = "x86_64"))]
            preflight_binding,
        })
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn reserve_windows_candidate(
        &self,
        inputs: &AdmittedRunInputs,
    ) -> Result<Option<windows_candidate::Pending>, BrainAnalysisAdmission> {
        let mut candidate = None;

        #[cfg(test)]
        if let Some(fixture) = self.test_candidate_route.lock().unwrap().take() {
            if inputs.privacy_admission.is_none() || inputs.executable.registered_codex.is_none() {
                return Err(unavailable(
                    "Windows candidate requires registered privacy admission",
                ));
            }
            candidate = Some(
                windows_candidate::Pending::reserve(fixture, self.timeout())
                    .map_err(|error| unavailable(error.to_string()))?,
            );
        }

        #[cfg(feature = "windows-brain-qualification")]
        if windows_candidate::inherited_fixture_enabled() {
            if inputs.privacy_admission.is_none() {
                return Err(unavailable(
                    "Inherited Windows Brain qualification requires privacy admission",
                ));
            }
            candidate = Some(
                windows_candidate::inherited_fixture_launch(
                    &inputs.workspace.workspace_path,
                    inputs.config.profile,
                    &inputs.config.model,
                    inputs.config.reasoning_effort.as_deref(),
                    &inputs.executable,
                    self.timeout(),
                )
                .map_err(|error| unavailable(error.to_string()))?,
            );
        }

        if requires_registered_owner(
            registered_owner_enabled(),
            inputs.preflight_binding.is_some(),
            inputs.executable.registered_codex.is_some(),
        ) {
            if inputs.privacy_admission.is_none()
                || inputs.executable.registered_codex.is_none()
                || inputs.preflight_binding != inputs.executable.registered_codex
            {
                return Err(unavailable(
                    "Windows native Brain owner requires the unchanged registered privacy admission",
                ));
            }
            candidate = Some(
                windows_candidate::Pending::reserve_registered(
                    self.timeout(),
                    #[cfg(feature = "windows-brain-qualification")]
                    (
                        &inputs.workspace.workspace_path,
                        &inputs.config.model,
                        inputs.config.reasoning_effort.as_deref(),
                    ),
                )
                .map_err(|error| unavailable(error.to_string()))?,
            );
        }

        Ok(candidate)
    }

    #[allow(clippy::too_many_arguments)]
    fn register_admitted_run(
        &self,
        state: &AppState,
        runtime_root: &Path,
        workspace: &WorkspaceCapture,
        active: &Arc<ActiveRun>,
        run_record: BrainAnalysisRunRecord,
        is_manual: bool,
        git_head: &Option<String>,
        bundle_version: &str,
        today_utc: &str,
    ) -> Result<Option<Arc<WorkspaceLease>>, AdmissionRejection> {
        let blocked = |admission| Box::new((admission, BackgroundTriggerOutcome::Blocked));
        let Ok(mut registry) = self.runs.lock() else {
            return Err(blocked(unavailable(
                "Brain analysis runner lock unavailable",
            )));
        };
        check_registry_admission_available(&registry, workspace).map_err(blocked)?;

        let Ok(workspace_guard) = state.workspace.lock() else {
            return Err(blocked(unavailable("Workspace state unavailable")));
        };
        let Some(selected) = workspace_guard
            .as_ref()
            .filter(|selected| active.matches_workspace(Some(selected)))
        else {
            return Err(blocked(unavailable(
                "Workspace changed before Brain analysis started",
            )));
        };

        let store = BrainAnalysisStore::open(&workspace.metadata_root);
        if !is_manual {
            reserve_background_run_slot(&store, runtime_root, today_utc, git_head, bundle_version)?;
        }

        // Even an attempt that completes before a preview's final check
        // invalidates the captured generation. No preview waits on this lock.
        registry.preview_generation = registry.preview_generation.saturating_add(1);
        if let Err(error) = store.save_run(run_record) {
            if !is_manual {
                let _ = BackgroundUsageStore::open(runtime_root).release_background_run(today_utc);
            }
            return Err(blocked(unavailable(format!(
                "Failed to persist Brain analysis run: {error}"
            ))));
        }

        registry
            .active
            .insert(workspace.workspace_key.clone(), active.clone());
        registry.in_flight.push(active.clone());
        Ok(selected.lease.clone())
    }

    fn admit_run_internal(
        &self,
        state: Arc<AppState>,
        runtime_root: PathBuf,
        is_manual: bool,
        focus_request: Option<(String, String)>,
    ) -> (BrainAnalysisAdmission, BackgroundTriggerOutcome) {
        let blocked = |admission| (admission, BackgroundTriggerOutcome::Blocked);
        let inputs =
            match self.prepare_admitted_run_inputs(&state, &runtime_root, is_manual, focus_request)
            {
                Ok(inputs) => inputs,
                Err(admission) => return blocked(admission),
            };

        #[cfg(all(windows, target_arch = "x86_64"))]
        let candidate = match self.reserve_windows_candidate(&inputs) {
            Ok(candidate) => candidate,
            Err(admission) => return blocked(admission),
        };

        let AdmittedRunInputs {
            workspace,
            focus_target,
            config,
            executable,
            bundle,
            rubric,
            privacy_admission,
            ..
        } = inputs;

        let git_head = read_git_head(&workspace.workspace_path);
        let today_utc = utc_day_string();
        let started_at = now_iso();
        let run_id = format!("brain-run-{}", uuid::Uuid::new_v4());
        let run_record = BrainAnalysisRunRecord {
            id: run_id.clone(),
            state: BrainAnalysisRunState::Running,
            is_manual,
            provider: config.profile.id().to_string(),
            model: config.model.clone(),
            reasoning_effort: config.reasoning_effort.clone(),
            started_at,
            completed_at: None,
            error: None,
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: focus_target.as_ref().map(|f| f.concept_id.clone()),
            focus_snapshot_id: focus_target.as_ref().map(|f| f.snapshot_id.clone()),
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        };
        let active = Arc::new(ActiveRun::new(
            run_record.clone(),
            workspace.workspace_path.clone(),
            workspace.workspace_instance_id,
            workspace.metadata_root.clone(),
            workspace.lease.clone(),
        ));

        let lease = match self.register_admitted_run(
            &state,
            &runtime_root,
            &workspace,
            &active,
            run_record,
            is_manual,
            &git_head,
            &bundle.version,
            &today_utc,
        ) {
            Ok(lease) => lease,
            Err(rejection) => return *rejection,
        };
        // Construct before submission so dropping an unpolled task unregisters it.
        // Guard drop must run outside the workspace and registry locks.
        let custody = ActiveRunGuard {
            state,
            workspace_key: workspace.workspace_key.clone(),
            active,
            lease,
        };

        let latched_head = git_head.clone();
        let latched_bundle_version = bundle.version.clone();
        let timeout = self.timeout();
        #[cfg(test)]
        let (test_task, test_publication) = self
            .test_run_observer
            .lock()
            .unwrap()
            .take()
            .map_or((None, None), |observer| {
                (Some(observer.task), observer.publication)
            });
        let task = tokio::spawn(async move {
            run_brain_analysis_task(
                custody,
                runtime_root,
                today_utc,
                workspace,
                config,
                executable,
                privacy_admission,
                bundle,
                rubric,
                git_head,
                is_manual,
                focus_target,
                timeout,
                #[cfg(test)]
                test_publication,
                #[cfg(all(windows, target_arch = "x86_64"))]
                candidate,
            )
            .await;
        });
        #[cfg(test)]
        if let Some(observer) = test_task {
            let _ = observer.send(task);
        }
        #[cfg(not(test))]
        drop(task);

        (
            BrainAnalysisAdmission {
                outcome: "started".into(),
                run_id: Some(run_id),
                reason: None,
                blocked_reason: None,
            },
            BackgroundTriggerOutcome::Started {
                git_head: latched_head,
                bundle_version: latched_bundle_version,
            },
        )
    }

    fn release_active_run(&self, workspace_key: &str, active: &Arc<ActiveRun>) {
        if let Ok(mut registry) = self.runs.lock() {
            if registry
                .active
                .get(workspace_key)
                .is_some_and(|existing| Arc::ptr_eq(existing, active))
            {
                registry.active.remove(workspace_key);
            }
            registry
                .in_flight
                .retain(|existing| !Arc::ptr_eq(existing, active));
        }
        active.mark_finished();
    }
}

pub(crate) fn spawn_background_on_workspace_selected(state: Arc<AppState>) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        let runtime = crate::taskmaster::assessment_access::runtime_for(&state);
        let runtime_root = runtime.root_path().to_path_buf();
        state
            .brain_analysis
            .notify_workspace_selected(state.clone(), runtime_root);
    });
}

pub(crate) fn spawn_background_on_git_head_change(state: Arc<AppState>) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        let runtime = crate::taskmaster::assessment_access::runtime_for(&state);
        let runtime_root = runtime.root_path().to_path_buf();
        state
            .brain_analysis
            .observe_workspace_git_head(state.clone(), runtime_root);
    });
}

struct ActiveRunGuard {
    state: Arc<AppState>,
    workspace_key: String,
    active: Arc<ActiveRun>,
    lease: Option<Arc<WorkspaceLease>>,
}

impl Drop for ActiveRunGuard {
    fn drop(&mut self) {
        // Release our lease before the registry and its waiters observe settlement.
        drop(self.lease.take());
        self.state
            .brain_analysis
            .release_active_run(&self.workspace_key, &self.active);
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_brain_analysis_task(
    custody: ActiveRunGuard,
    runtime_root: PathBuf,
    today_utc: String,
    workspace: WorkspaceCapture,
    config: ResolvedConfig,
    executable: ResolvedCliExecutable,
    privacy_admission: Option<TaskmasterAdmissionReceipt>,
    bundle: KnowledgeBundle,
    rubric: ReadinessRubric,
    git_head: Option<String>,
    is_manual: bool,
    focus_target: Option<FocusTarget>,
    timeout: Duration,
    #[cfg(test)] test_publication: Option<TestPublicationPause>,
    #[cfg(all(windows, target_arch = "x86_64"))] candidate: Option<windows_candidate::Pending>,
) {
    let state = &custody.state;
    let active = &custody.active;

    if active.is_cancelled() {
        return;
    }

    if privacy_admission.is_none() && !executable.is_current() {
        persist_failed_run(
            state,
            active,
            "Registered Codex CLI selection changed before launch".into(),
        );
        return;
    }

    let launch_executable = executable.launch_executable();

    let prepared = match build_cli_invocation(
        config.profile,
        &launch_executable,
        &workspace.workspace_path,
        &config.model,
        config.reasoning_effort.as_deref(),
        &bundle,
        &rubric,
        &workspace.observations,
        focus_target.as_ref(),
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            persist_failed_run(state, active, error);
            return;
        }
    };

    let privacy_admission = privacy_admission.map(Arc::new);
    let privacy_spawn = privacy_admission
        .as_ref()
        .map(|receipt| PrivacySpawnContext {
            state: Arc::clone(state),
            runtime_root: runtime_root.clone(),
            receipt: receipt.clone(),
        });
    #[cfg(all(windows, target_arch = "x86_64"))]
    let (execution, custody) = if let Some(candidate) = candidate {
        let Some(privacy) = privacy_spawn else {
            return;
        };
        let Some(settled) = candidate
            .run(custody, prepared, executable.clone(), privacy)
            .await
        else {
            return;
        };
        settled
    } else {
        let execution =
            execute_cli_invocation(prepared, &executable, active, timeout, privacy_spawn).await;
        (execution, custody)
    };
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let execution =
        execute_cli_invocation(prepared, &executable, active, timeout, privacy_spawn).await;
    let state = &custody.state;
    let active = &custody.active;
    if active.is_cancelled() {
        return;
    }

    let raw_stdout = match execution {
        CliOutcome::Cancelled => return,
        CliOutcome::BlockedPrivacy(reason) => {
            if !is_manual {
                let _ =
                    BackgroundUsageStore::open(&runtime_root).release_background_run(&today_utc);
            }
            persist_blocked_run(state, active, reason.code());
            return;
        }
        CliOutcome::TimedOut => {
            persist_failed_run(
                state,
                active,
                format!(
                    "Brain analysis timed out after {}s",
                    timeout.as_secs().max(1)
                ),
            );
            return;
        }
        CliOutcome::Failed(error) => {
            persist_failed_run(state, active, error);
            return;
        }
        CliOutcome::Completed {
            exit_code,
            stdout,
            stderr,
        } => {
            if exit_code != Some(0) {
                let reason = classify_cli_failure(config.profile, &stderr, &stdout, exit_code);
                persist_failed_run(state, active, reason);
                return;
            }
            stdout
        }
    };

    let _ = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let settled = test_publication.map(|pause| {
            let _ = pause.started.send(());
            // Dropping the test's sender also resumes the worker on unwind.
            let _ = pause.resume.recv();
            pause.settled
        });
        finalize_completed_brain_analysis(
            &custody.state,
            &custody.active,
            &workspace,
            &config,
            &executable,
            privacy_admission
                .as_deref()
                .map(|receipt| (receipt, runtime_root.as_path())),
            &bundle,
            &rubric,
            git_head,
            is_manual,
            focus_target.as_ref(),
            &raw_stdout,
        );
        drop(custody);
        #[cfg(test)]
        if let Some(settled) = settled {
            let _ = settled.send(());
        }
    })
    .await;
}

fn extract_profile_output(profile: NativeProfile, raw_stdout: &str) -> Result<String, String> {
    match profile {
        NativeProfile::Codex => extract_codex_output(raw_stdout),
        NativeProfile::Claude => extract_claude_output(raw_stdout),
        NativeProfile::Ollama => Err(UNSUPPORTED_PROVIDER_REASON.into()),
    }
}

fn finalize_locked_publication<F>(state: &AppState, active: &ActiveRun, publish: F) -> bool
where
    F: FnOnce() -> Result<(), String>,
{
    let mut control = active
        .control
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if control.cancelled || control.finalized {
        return false;
    }
    let Ok(workspace_guard) = state.workspace.lock() else {
        control.finalized = true;
        return false;
    };
    if !active.matches_workspace(workspace_guard.as_ref()) {
        control.finalized = true;
        return false;
    }
    match publish() {
        Ok(()) => {
            control.finalized = true;
            true
        }
        Err(error) => {
            persist_failed_run_locked(active, &mut control, workspace_guard.as_ref(), error);
            false
        }
    }
}

fn admit_and_notify_publication<F>(
    state: &AppState,
    active: &ActiveRun,
    executable: &ResolvedCliExecutable,
    privacy_revalidation: Option<(&TaskmasterAdmissionReceipt, &Path)>,
    publish: F,
) where
    F: FnOnce() -> bool,
{
    let published = if let Some((receipt, runtime_root)) = privacy_revalidation {
        let runtime = state.brain_analysis.open_runtime(runtime_root);
        match receipt.admit_publication(state, &runtime, publish) {
            Ok(published) => published,
            Err(reason) => {
                persist_blocked_run(state, active, reason.code());
                return;
            }
        }
    } else {
        if !executable.is_current() {
            persist_failed_run(
                state,
                active,
                "Registered Codex CLI selection changed during Brain analysis".into(),
            );
            return;
        }
        publish()
    };

    if published {
        state.updates.recommendations_changed();
    }
}

#[allow(clippy::too_many_arguments)]
fn finalize_focused_brain_analysis(
    state: &AppState,
    active: &ActiveRun,
    workspace: &WorkspaceCapture,
    executable: &ResolvedCliExecutable,
    privacy_revalidation: Option<(&TaskmasterAdmissionReceipt, &Path)>,
    rubric: &ReadinessRubric,
    git_head: Option<String>,
    focus: &FocusTarget,
    raw_json: &str,
) {
    let focused_output = match validate_focused_output(raw_json, rubric, &focus.concept_id) {
        Ok(parsed) => parsed,
        Err(error) => {
            persist_failed_run(
                state,
                active,
                format!("Invalid focused Brain analysis output: {error}"),
            );
            return;
        }
    };

    admit_and_notify_publication(state, active, executable, privacy_revalidation, move || {
        finalize_locked_publication(state, active, move || {
            let (published_recommendation_ids, outcome_note) = match focused_output.recommendation {
                Some(rec) => {
                    let ids = super::publish_focused_brain_analysis_recommendation(
                        &workspace.recommendation_store,
                        &workspace.workspace_id,
                        &focus.snapshot_id,
                        git_head.as_deref(),
                        &rec,
                    )
                    .map_err(|error| format!("Failed to publish Brain recommendation: {error}"))?;
                    let note = if ids.is_empty() {
                        "An active or completed recommendation already covers this finding.".into()
                    } else {
                        focused_output.summary
                    };
                    (ids, Some(note))
                }
                None => (Vec::new(), Some(focused_output.summary)),
            };
            let completed_run = BrainAnalysisRunRecord {
                state: BrainAnalysisRunState::Succeeded,
                completed_at: Some(now_iso()),
                error: None,
                blocked_reason: None,
                snapshot_id: None,
                outcome_note,
                published_recommendation_ids,
                ..active.run.clone()
            };
            BrainAnalysisStore::open(&active.metadata_root)
                .save_run(completed_run)
                .map_err(|error| format!("Failed to save focused Brain run: {error}"))
        })
    });
}

#[allow(clippy::too_many_arguments)]
fn finalize_completed_brain_analysis(
    state: &AppState,
    active: &ActiveRun,
    workspace: &WorkspaceCapture,
    config: &ResolvedConfig,
    executable: &ResolvedCliExecutable,
    privacy_revalidation: Option<(&TaskmasterAdmissionReceipt, &Path)>,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    git_head: Option<String>,
    is_manual: bool,
    focus_target: Option<&FocusTarget>,
    raw_stdout: &str,
) {
    let raw_json = match extract_profile_output(config.profile, raw_stdout) {
        Ok(json) => json,
        Err(error) => {
            persist_failed_run(state, active, error);
            return;
        }
    };

    if let Some(focus) = focus_target {
        finalize_focused_brain_analysis(
            state,
            active,
            workspace,
            executable,
            privacy_revalidation,
            rubric,
            git_head,
            focus,
            &raw_json,
        );
        return;
    }

    let (output, coverage, overall_score) = match validate_and_score(&raw_json, rubric) {
        Ok(scored) => scored,
        Err(error) => {
            persist_failed_run(
                state,
                active,
                format!("Invalid Brain analysis output: {error}"),
            );
            return;
        }
    };

    let snapshot_id = format!("brain-snapshot-{}", uuid::Uuid::new_v4());
    admit_and_notify_publication(state, active, executable, privacy_revalidation, move || {
        finalize_locked_publication(state, active, move || {
            let recommendation_ids = super::publish_brain_analysis_recommendations(
                &workspace.recommendation_store,
                &workspace.workspace_id,
                &snapshot_id,
                git_head.as_deref(),
                is_manual,
                &output.recommendations,
            )
            .map_err(|error| format!("Failed to publish Brain recommendations: {error}"))?;
            let completed_at = now_iso();
            let snapshot = BrainAnalysisSnapshot {
                id: snapshot_id.clone(),
                started_at: active.run.started_at.clone(),
                completed_at: completed_at.clone(),
                provider: config.profile.id().to_string(),
                model: config.model.clone(),
                reasoning_effort: config.reasoning_effort.clone(),
                git_head,
                bundle_version: bundle.version.clone(),
                summary: output.summary,
                concepts: output.concepts,
                coverage,
                overall_score,
                recommendation_ids,
            };
            let completed_run = BrainAnalysisRunRecord {
                state: BrainAnalysisRunState::Succeeded,
                completed_at: Some(completed_at),
                error: None,
                blocked_reason: None,
                snapshot_id: Some(snapshot_id),
                ..active.run.clone()
            };
            BrainAnalysisStore::open(&active.metadata_root)
                .record_completed_run(completed_run, snapshot)
                .map_err(|error| format!("Failed to save Brain analysis snapshot: {error}"))
        })
    });
}

fn persist_blocked_run(state: &AppState, active: &ActiveRun, blocked_reason: &str) {
    let mut control = active
        .control
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if control.cancelled || control.finalized {
        return;
    }
    let Ok(workspace_guard) = state.workspace.lock() else {
        control.finalized = true;
        return;
    };
    control.finalized = true;
    if !active.matches_workspace(workspace_guard.as_ref()) {
        return;
    }
    let blocked_run = BrainAnalysisRunRecord {
        state: BrainAnalysisRunState::Blocked,
        completed_at: Some(now_iso()),
        error: None,
        blocked_reason: Some(blocked_reason.to_string()),
        snapshot_id: None,
        ..active.run.clone()
    };
    if let Err(store_error) = BrainAnalysisStore::open(&active.metadata_root).save_run(blocked_run)
    {
        tracing::warn!(error = %store_error, "failed to persist blocked Brain analysis run");
    }
}

fn persist_failed_run(state: &AppState, active: &ActiveRun, error: String) {
    let mut control = active
        .control
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if control.cancelled || control.finalized {
        return;
    }
    let Ok(workspace_guard) = state.workspace.lock() else {
        control.finalized = true;
        return;
    };
    persist_failed_run_locked(active, &mut control, workspace_guard.as_ref(), error);
}

fn persist_failed_run_locked(
    active: &ActiveRun,
    control: &mut ActiveRunControl,
    current_workspace: Option<&crate::WorkspaceState>,
    error: String,
) {
    control.finalized = true;
    if !active.matches_workspace(current_workspace) {
        return;
    }
    let failed_run = BrainAnalysisRunRecord {
        state: BrainAnalysisRunState::Failed,
        completed_at: Some(now_iso()),
        error: Some(error),
        blocked_reason: None,
        snapshot_id: None,
        ..active.run.clone()
    };
    if let Err(store_error) = BrainAnalysisStore::open(&active.metadata_root).save_run(failed_run) {
        tracing::warn!(error = %store_error, "failed to persist failed Brain analysis run");
    }
}

struct PrivacySpawnContext {
    state: Arc<AppState>,
    runtime_root: PathBuf,
    receipt: Arc<TaskmasterAdmissionReceipt>,
}

enum CliOutcome {
    Completed {
        exit_code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    TimedOut,
    Cancelled,
    BlockedPrivacy(TaskmasterPrivacyBlockReason),
    Failed(String),
}

#[cfg(all(test, unix))]
fn observe_test_spawn_outcome(
    handle: &tokio::runtime::Handle,
    after: TestSpawnPause<Result<Option<u32>, TaskmasterPrivacyBlockReason>>,
    cleaned: tokio::sync::oneshot::Sender<std::io::Result<()>>,
    mut outcome: Result<std::io::Result<tokio::process::Child>, TaskmasterPrivacyBlockReason>,
) -> Result<std::io::Result<tokio::process::Child>, TaskmasterPrivacyBlockReason> {
    let observed = outcome
        .as_ref()
        .map_err(|reason| *reason)
        .map(|result| result.as_ref().ok().and_then(tokio::process::Child::id));
    after.pause(observed);
    // Keep the exact fixture child available for emergency cleanup even
    // after its real waiter has been aborted.
    let cleanup = match &mut outcome {
        Ok(Ok(child)) => handle.block_on(async {
            if child.try_wait()?.is_some() {
                return Err(std::io::Error::other(
                    "fixture child exited before the handoff witness released it",
                ));
            }
            child.start_kill()?;
            tokio::time::timeout(Duration::from_secs(5), child.wait())
                .await
                .map_err(std::io::Error::other)??;
            Ok(())
        }),
        _ => Ok(()),
    };
    let _ = cleaned.send(cleanup);
    outcome
}

async fn spawn_cli_child_with_privacy(
    mut command: tokio::process::Command,
    active: &ActiveRun,
    ctx: PrivacySpawnContext,
) -> Result<tokio::process::Child, CliOutcome> {
    if active.is_cancelled() {
        return Err(CliOutcome::Cancelled);
    }
    let handle = tokio::runtime::Handle::current();
    #[cfg(all(test, unix))]
    let spawn_observer = ctx
        .state
        .brain_analysis
        .test_spawn_observer
        .lock()
        .unwrap()
        .take();
    let spawn_attempt = tokio::task::spawn_blocking(move || {
        let _enter = handle.enter();
        #[cfg(all(test, unix))]
        let spawn_observer = spawn_observer.map(|observer| {
            observer.before.pause(());
            (observer.after, observer.cleaned)
        });
        let runtime = ctx.state.brain_analysis.open_runtime(&ctx.runtime_root);
        let outcome = ctx
            .receipt
            .check_route_executable_current(&ctx.state, &runtime)
            .and_then(|()| {
                ctx.receipt
                    .admit_process_spawn(&ctx.state, &runtime, || command.spawn())
            });
        #[cfg(all(test, unix))]
        if let Some((after, cleaned)) = spawn_observer {
            return observe_test_spawn_outcome(&handle, after, cleaned, outcome);
        }
        outcome
    })
    .await;
    match spawn_attempt {
        Ok(Ok(Ok(child))) => Ok(child),
        Ok(Ok(Err(error))) => Err(CliOutcome::Failed(format!(
            "Failed to start Brain analysis CLI: {error}"
        ))),
        Ok(Err(reason)) => Err(CliOutcome::BlockedPrivacy(reason)),
        Err(_) => Err(CliOutcome::BlockedPrivacy(
            TaskmasterPrivacyBlockReason::AuthorityUnavailable,
        )),
    }
}

async fn spawn_cli_child(
    mut command: tokio::process::Command,
    active: &ActiveRun,
    privacy_spawn: Option<PrivacySpawnContext>,
) -> Result<tokio::process::Child, CliOutcome> {
    if let Some(ctx) = privacy_spawn {
        spawn_cli_child_with_privacy(command, active, ctx).await
    } else {
        command.spawn().map_err(|error| {
            CliOutcome::Failed(format!("Failed to start Brain analysis CLI: {error}"))
        })
    }
}

#[cfg(windows)]
enum WindowsAttachOutcome {
    Attached,
    Cancelled,
    Failed(String),
}

#[cfg(windows)]
fn attach_child_to_job_and_resume(
    raw_handle: std::os::windows::io::RawHandle,
    process_id: u32,
    process_job: &Arc<crate::process_job::ProcessJob>,
    #[cfg(target_arch = "x86_64")] executable: &ResolvedCliExecutable,
    active: &ActiveRun,
) -> WindowsAttachOutcome {
    let mut cancelled_during_spawn = false;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let mut custody_failure: Option<String> = None;
    let attach_result = process_job.attach_and_resume_raw(raw_handle, process_id, || {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(binding) = executable.registered_codex.as_ref() {
            // SAFETY: `child` owns `raw_handle` and remains alive and suspended
            // with query access until `attach_and_resume_raw` resumes it.
            if let Err(error) = unsafe { binding.verify_child_handle(raw_handle) } {
                custody_failure = Some(format!(
                    "Registered Codex CLI verification failed before launch: {error}"
                ));
                return Err(error);
            }
        }
        let mut control = active
            .control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if control.cancelled {
            cancelled_during_spawn = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "Brain analysis cancelled during launch",
            ));
        }
        control.child_pid = Some(process_id);
        control.process_job = Some(process_job.clone());
        Ok(())
    });
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let custody_failure: Option<String> = None;

    if cancelled_during_spawn {
        WindowsAttachOutcome::Cancelled
    } else if let Some(message) = custody_failure {
        WindowsAttachOutcome::Failed(message)
    } else if let Err(error) = attach_result {
        if let Ok(mut control) = active.control.lock() {
            control.child_pid = None;
            control.process_job = None;
        }
        WindowsAttachOutcome::Failed(format!(
            "Failed to attach Brain analysis CLI to Windows process job: {error}"
        ))
    } else {
        WindowsAttachOutcome::Attached
    }
}

#[cfg(windows)]
async fn attach_spawned_child(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    process_job: &Arc<crate::process_job::ProcessJob>,
    #[cfg(target_arch = "x86_64")] executable: &ResolvedCliExecutable,
    active: &ActiveRun,
) -> Result<(), CliOutcome> {
    let attach_outcome = match (child.raw_handle(), pid) {
        (None, _) => WindowsAttachOutcome::Failed(
            "Brain analysis CLI process handle unavailable before job attachment".into(),
        ),
        (_, None) => WindowsAttachOutcome::Failed(
            "Brain analysis CLI process ID unavailable before job attachment".into(),
        ),
        (Some(raw_handle), Some(process_id)) => attach_child_to_job_and_resume(
            raw_handle,
            process_id,
            process_job,
            #[cfg(target_arch = "x86_64")]
            executable,
            active,
        ),
    };
    match attach_outcome {
        WindowsAttachOutcome::Attached => Ok(()),
        WindowsAttachOutcome::Cancelled => {
            kill_and_reap_child(child, pid, Some(process_job.as_ref())).await;
            Err(CliOutcome::Cancelled)
        }
        WindowsAttachOutcome::Failed(message) => {
            kill_and_reap_child(child, pid, Some(process_job.as_ref())).await;
            Err(CliOutcome::Failed(message))
        }
    }
}

#[cfg(not(windows))]
async fn attach_spawned_child(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    active: &ActiveRun,
) -> Result<(), CliOutcome> {
    let cancelled_during_spawn = {
        let mut control = active
            .control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if control.cancelled {
            true
        } else {
            control.child_pid = pid;
            false
        }
    };
    if cancelled_during_spawn {
        kill_and_reap_child(child, pid).await;
        return Err(CliOutcome::Cancelled);
    }
    Ok(())
}

async fn drain_stdout_task(
    stdout_task: &mut Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
) -> Result<String, String> {
    let Some(handle) = stdout_task.as_mut() else {
        return Ok(String::new());
    };
    let result = handle.await;
    *stdout_task = None;
    match result {
        Ok(Ok(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("Failed to read CLI stdout".into()),
    }
}

async fn drain_stderr_task(
    stderr_task: &mut Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
) -> String {
    let Some(handle) = stderr_task.as_mut() else {
        return String::new();
    };
    let result = handle.await;
    *stderr_task = None;
    match result {
        Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        Ok(Err(_)) | Err(_) => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn cleanup_aborted_cli_child(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    #[cfg(windows)] process_job: Option<&crate::process_job::ProcessJob>,
    active: &ActiveRun,
    stdin_task: Option<tokio::task::JoinHandle<()>>,
    stdout_task: Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
    stderr_task: Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
) {
    kill_and_reap_child(
        child,
        pid,
        #[cfg(windows)]
        process_job,
    )
    .await;
    clear_active_process_ownership(active);
    abort_cli_stream_tasks(stdin_task, stdout_task, stderr_task).await;
}

async fn wait_for_cli_child(
    mut child: tokio::process::Child,
    pid: Option<u32>,
    #[cfg(windows)] process_job: Option<&crate::process_job::ProcessJob>,
    prompt: String,
    active: &ActiveRun,
    timeout: Duration,
) -> CliOutcome {
    let mut stdin_task = child.stdin.take().map(|mut stdin| {
        tokio::spawn(async move {
            let _ = stdin.write_all(prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        })
    });
    let mut stdout_task = child
        .stdout
        .take()
        .map(|stdout| tokio::spawn(read_bounded_stream(stdout, MAX_CLI_STDOUT_BYTES)));
    let mut stderr_task = child
        .stderr
        .take()
        .map(|stderr| tokio::spawn(read_bounded_stream(stderr, MAX_CLI_STDERR_BYTES)));

    let deadline = tokio::time::Instant::now() + timeout;
    let mut cancel_rx = active.subscribe_cancel();
    let outcome = {
        let wait_and_drain = async {
            let status = child
                .wait()
                .await
                .map_err(|error| format!("Failed waiting for Brain analysis CLI: {error}"))?;
            if let Some(handle) = stdin_task.as_mut() {
                let _ = handle.await;
                stdin_task = None;
            }
            let stdout = drain_stdout_task(&mut stdout_task).await?;
            let stderr = drain_stderr_task(&mut stderr_task).await;
            Ok((status, stdout, stderr))
        };

        tokio::select! {
            result = wait_and_drain => Ok(result),
            _ = cancel_rx.wait_for(|&cancelled| cancelled) => Err(true),
            _ = tokio::time::sleep_until(deadline) => Err(false),
        }
    };

    match outcome {
        Err(is_cancel) => {
            cleanup_aborted_cli_child(
                &mut child,
                pid,
                #[cfg(windows)]
                process_job,
                active,
                stdin_task,
                stdout_task,
                stderr_task,
            )
            .await;
            if is_cancel || active.is_cancelled() {
                CliOutcome::Cancelled
            } else {
                CliOutcome::TimedOut
            }
        }
        Ok(Err(error)) => {
            cleanup_aborted_cli_child(
                &mut child,
                pid,
                #[cfg(windows)]
                process_job,
                active,
                stdin_task,
                stdout_task,
                stderr_task,
            )
            .await;
            if active.is_cancelled() {
                CliOutcome::Cancelled
            } else {
                CliOutcome::Failed(error)
            }
        }
        Ok(Ok((status, stdout, stderr))) => {
            let cancelled = clear_active_process_ownership(active);
            if cancelled {
                CliOutcome::Cancelled
            } else {
                CliOutcome::Completed {
                    exit_code: status.code(),
                    stdout,
                    stderr,
                }
            }
        }
    }
}

async fn execute_cli_invocation(
    prepared: PreparedCliInvocation,
    executable: &ResolvedCliExecutable,
    active: &ActiveRun,
    timeout: Duration,
    privacy_spawn: Option<PrivacySpawnContext>,
) -> CliOutcome {
    let PreparedCliInvocation {
        command: std_command,
        prompt,
        _temp_files,
        ..
    } = prepared;

    if active.is_cancelled() {
        return CliOutcome::Cancelled;
    }

    if privacy_spawn.is_none() && !executable.is_current() {
        return CliOutcome::Failed("Registered Codex CLI selection changed before launch".into());
    }

    let mut command = tokio::process::Command::from(std_command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    let process_job = {
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
        match crate::process_job::ProcessJob::new() {
            Ok(job) => Arc::new(job),
            Err(error) => {
                return CliOutcome::Failed(format!(
                    "Failed to create Windows process job for Brain analysis CLI: {error}"
                ));
            }
        }
    };

    let mut child = match spawn_cli_child(command, active, privacy_spawn).await {
        Ok(child) => child,
        Err(outcome) => return outcome,
    };

    let pid = child.id();
    #[cfg(windows)]
    if let Err(outcome) = attach_spawned_child(
        &mut child,
        pid,
        &process_job,
        #[cfg(target_arch = "x86_64")]
        executable,
        active,
    )
    .await
    {
        return outcome;
    }
    #[cfg(not(windows))]
    if let Err(outcome) = attach_spawned_child(&mut child, pid, active).await {
        return outcome;
    }

    wait_for_cli_child(
        child,
        pid,
        #[cfg(windows)]
        Some(process_job.as_ref()),
        prompt,
        active,
        timeout,
    )
    .await
}

fn clear_active_process_ownership(active: &ActiveRun) -> bool {
    let mut control = active
        .control
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    control.child_pid = None;
    #[cfg(windows)]
    {
        control.process_job = None;
    }
    control.cancelled
}

async fn abort_cli_stream_tasks(
    stdin_task: Option<tokio::task::JoinHandle<()>>,
    stdout_task: Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
    stderr_task: Option<tokio::task::JoinHandle<Result<Vec<u8>, String>>>,
) {
    if let Some(handle) = stdin_task {
        handle.abort();
        let _ = tokio::time::timeout(Duration::from_millis(200), handle).await;
    }
    if let Some(handle) = stdout_task {
        handle.abort();
        let _ = tokio::time::timeout(Duration::from_millis(200), handle).await;
    }
    if let Some(handle) = stderr_task {
        handle.abort();
        let _ = tokio::time::timeout(Duration::from_millis(200), handle).await;
    }
}

async fn kill_and_reap_child(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    #[cfg(windows)] process_job: Option<&crate::process_job::ProcessJob>,
) {
    #[cfg(windows)]
    if let Some(job) = process_job {
        let _ = job.terminate();
    }
    if let Some(pid) = pid {
        terminate_process_group(pid);
    }
    if child.id().is_some() {
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    }
}

fn terminate_process_group(pid: u32) {
    #[cfg(unix)]
    {
        if let Ok(pgid) = libc::pid_t::try_from(pid) {
            if pgid > 0 {
                // SAFETY: child was spawned as process group leader (`process_group(0)`).
                let _ = unsafe { libc::kill(-pgid, libc::SIGKILL) };
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

async fn read_bounded_stream<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let count = reader
            .read(&mut chunk)
            .await
            .map_err(|error| format!("Failed reading CLI output: {error}"))?;
        if count == 0 {
            break;
        }
        if output.len().saturating_add(count) > max_bytes {
            return Err(format!(
                "Brain analysis CLI output exceeded {max_bytes} byte limit"
            ));
        }
        output.extend_from_slice(&chunk[..count]);
    }
    Ok(output)
}

enum BackgroundGuardrailRejection {
    Cooldown(String),
    Unchanged(String),
}

impl BackgroundGuardrailRejection {
    #[cfg(test)]
    fn into_message(self) -> String {
        match self {
            Self::Cooldown(msg) | Self::Unchanged(msg) => msg,
        }
    }
}

#[cfg(test)]
fn check_background_guardrails(
    stored: &BrainAnalysisFile,
    runtime_root: &Path,
    today_utc: &str,
    current_git_head: Option<&str>,
    current_bundle_version: &str,
) -> Result<(), String> {
    evaluate_workspace_background_guardrails(stored, current_git_head, current_bundle_version)
        .map_err(BackgroundGuardrailRejection::into_message)?;
    let usage = BackgroundUsageStore::open(runtime_root);
    let can_run = usage
        .can_run_background(today_utc, DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY)
        .map_err(|error| format!("Background usage budget unavailable: {error}"))?;
    if !can_run {
        return Err("Daily background Brain analysis limit reached".into());
    }
    Ok(())
}

fn evaluate_workspace_background_guardrails(
    stored: &BrainAnalysisFile,
    current_git_head: Option<&str>,
    current_bundle_version: &str,
) -> Result<(), BackgroundGuardrailRejection> {
    if let Some(latest) = stored.latest_snapshot() {
        let same_head = latest.git_head.as_deref() == current_git_head;
        let same_bundle = latest.bundle_version == current_bundle_version;
        if same_head && same_bundle {
            return Err(BackgroundGuardrailRejection::Unchanged(
                "Repository HEAD and Brain bundle are unchanged since last analysis".into(),
            ));
        }
    }

    let now = chrono::Utc::now();
    if let Some(last_attempt) = latest_attempt_timestamp(stored) {
        if now.signed_duration_since(last_attempt)
            < chrono::Duration::minutes(BACKGROUND_COOLDOWN_MINUTES)
        {
            return Err(BackgroundGuardrailRejection::Cooldown(
                "Workspace background Brain analysis cooldown is active".into(),
            ));
        }
    }

    Ok(())
}

fn latest_attempt_timestamp(stored: &BrainAnalysisFile) -> Option<chrono::DateTime<chrono::Utc>> {
    let mut candidates = Vec::new();
    if let Some(run) = &stored.current_run {
        if run.state != BrainAnalysisRunState::Blocked {
            if let Some(ts) = run.completed_at.as_deref().and_then(parse_utc_timestamp) {
                candidates.push(ts);
            }
            if let Some(ts) = parse_utc_timestamp(&run.started_at) {
                candidates.push(ts);
            }
        }
    }
    if let Some(snapshot) = stored.latest_snapshot() {
        if let Some(ts) = parse_utc_timestamp(&snapshot.completed_at) {
            candidates.push(ts);
        }
        if let Some(ts) = parse_utc_timestamp(&snapshot.started_at) {
            candidates.push(ts);
        }
    }
    candidates.into_iter().max()
}

fn parse_utc_timestamp(value: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

#[cfg(test)]
pub(crate) fn captured_observations(state: &Arc<AppState>) -> Result<usize, &'static str> {
    capture_workspace(state).map(|workspace| workspace.observations.len())
}

fn capture_workspace(state: &Arc<AppState>) -> Result<WorkspaceCapture, &'static str> {
    const NONE: &str = "No workspace is selected";
    let writes = crate::session_application::SessionApplication::new(state.clone()).sql_writes();
    // Read first: the store must not be waited for with the workspace locked.
    let saved = writes
        .as_ref()
        .map(|writes| writes.read_workspace_evidence())
        .transpose()
        .map_err(|error| {
            tracing::warn!(%error, "workflow evidence could not be read for Brain analysis");
            "Workflow evidence is not available. Try again."
        })?;
    let lock = state.workspace.lock().map_err(|_| NONE)?;
    let workspace = lock.as_ref().ok_or(NONE)?;
    let all = match (&writes, saved) {
        (Some(writes), Some(saved)) if writes.owns(workspace) => saved.observations,
        (None, _) if workspace.metadata.sql_store().is_none() => workspace
            .workflow_observations
            .workspace_observations()
            .unwrap_or_default(),
        _ => return Err("The workspace changed. Try again."),
    };
    let observations = super::context::recent_observations(&all, MAX_PROMPT_OBSERVATIONS)
        .cloned()
        .collect();
    Ok(WorkspaceCapture {
        workspace_key: workspace_key(&workspace.path),
        workspace_path: workspace.path.clone(),
        workspace_id: workspace.path.display().to_string(),
        workspace_instance_id: workspace.workflow_observations.instance_id(),
        metadata_root: workspace.metadata.root_path(),
        lease: workspace.lease.as_ref().map(Arc::downgrade),
        recommendation_store: workspace.recommendation_store.clone(),
        observations,
    })
}

pub(crate) fn resolve_brain_config(
    state: &AppState,
    selection: Option<&super::runtime::TaskmasterSelection>,
) -> Result<ResolvedConfig, String> {
    let Some(selection) = selection else {
        return Err("Select Codex or Claude Code in Settings → Recommendations".into());
    };
    let snapshot = state
        .harness_store
        .snapshot()
        .map_err(|_| "Harness configuration is unavailable".to_string())?;
    let profile = match NativeProfile::resolve(&snapshot, selection.provider.trim()) {
        Some(NativeProfile::Codex) => NativeProfile::Codex,
        Some(NativeProfile::Claude) => NativeProfile::Claude,
        Some(NativeProfile::Ollama) | None => return Err(UNSUPPORTED_PROVIDER_REASON.into()),
    };
    let model = selection.model.trim();
    if model.is_empty() {
        return Err("Select a model in Settings → Recommendations".into());
    }
    if !crate::providers::valid_native_model(model) {
        return Err("Selected Brain analysis model contains unsupported characters".into());
    }
    let reasoning_effort = selection
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            if matches!(value, "minimal" | "low" | "medium" | "high" | "xhigh") {
                Ok(value.to_string())
            } else {
                Err("Unsupported reasoning effort for Brain analysis".to_string())
            }
        })
        .transpose()?;
    Ok(ResolvedConfig {
        profile,
        model: model.to_string(),
        reasoning_effort,
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn resolve_windows_codex_selection<F>(
    selection: std::io::Result<crate::providers::native_inference::InstalledCodexSelection>,
    probe_inherited: F,
) -> Result<ResolvedCliExecutable, String>
where
    F: FnOnce() -> Option<PathBuf>,
{
    use crate::providers::native_inference::InstalledCodexSelection;
    match selection {
        Ok(InstalledCodexSelection::Registered(binding)) => {
            Ok(ResolvedCliExecutable::from_registered_codex(binding))
        }
        Ok(InstalledCodexSelection::Inherited) => probe_inherited()
            .filter(|path| path.is_absolute())
            .ok_or_else(|| "Installed Codex CLI selection changed during lookup".to_string())
            .and_then(ResolvedCliExecutable::from_path),
        Ok(InstalledCodexSelection::Missing) => Err("Codex CLI was not found on PATH".to_string()),
        Ok(InstalledCodexSelection::Indeterminate) => {
            Err("Installed Codex CLI selection could not be verified".to_string())
        }
        Err(_) => Err("Installed Codex CLI could not be pinned safely".to_string()),
    }
}

fn resolve_cli_executable(profile: NativeProfile) -> Result<ResolvedCliExecutable, String> {
    let command = profile
        .cli_command()
        .ok_or_else(|| UNSUPPORTED_PROVIDER_REASON.to_string())?;
    #[cfg(all(windows, target_arch = "x86_64"))]
    if profile == NativeProfile::Codex {
        use crate::providers::native_inference::RegisteredCodexBinding;
        return resolve_windows_codex_selection(RegisteredCodexBinding::resolve_current(), || {
            crate::harness::detect::probe_inherited_tool(command).map(|tool| tool.executable)
        });
    }
    crate::harness::detect::probe_installed_tool(command)
        .ok_or_else(|| format!("{} CLI was not found on PATH", profile.label()))
        .and_then(|tool| ResolvedCliExecutable::from_path(tool.executable))
}

fn load_verified_bundle_and_rubric(
    runtime: &TaskmasterRuntime,
) -> Result<(KnowledgeBundle, ReadinessRubric), String> {
    let verified = runtime.verified_brain_knowledge()?;
    let bundle = verified.bundle().clone();
    let rubric = bundle
        .readiness_rubric
        .clone()
        .ok_or_else(|| "Verified Brain readiness rubric is unavailable".to_string())?;
    rubric.validate(&bundle.pages)?;
    Ok((bundle, rubric))
}

fn read_git_head(workspace_path: &Path) -> Option<String> {
    let repo = git2::Repository::discover(workspace_path).ok()?;
    let head = repo.head().ok()?;
    head.peel_to_commit()
        .ok()
        .map(|commit| commit.id().to_string())
        .or_else(|| head.target().map(|oid| oid.to_string()))
}

fn recommendation_item_schema() -> Value {
    let concept_enum = json!(CONCEPT_IDS);
    let nullable_string = json!({"anyOf": [{"type": "string"}, {"type": "null"}]});
    let evidence_paths =
        json!({"type": "array", "maxItems": MAX_EVIDENCE_PATHS, "items": {"type": "string"}});

    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "title",
            "summary",
            "proposedImprovement",
            "expectedBenefit",
            "targetSurface",
            "priority",
            "conceptIds",
            "evidencePaths",
            "verificationHint"
        ],
        "properties": {
            "title": {"type": "string"},
            "summary": {"type": "string"},
            "proposedImprovement": {"type": "string"},
            "expectedBenefit": {"type": "string"},
            "targetSurface": {
                "type": "string",
                "enum": ["instructions", "skill", "test", "tooling", "documentation"]
            },
            "priority": {
                "type": "string",
                "enum": ["low", "medium", "high"]
            },
            "conceptIds": {
                "type": "array",
                "minItems": 1,
                "maxItems": 3,
                "items": {"type": "string", "enum": concept_enum}
            },
            "evidencePaths": evidence_paths,
            "verificationHint": nullable_string
        }
    })
}

fn focused_brain_analysis_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["summary", "recommendation"],
        "properties": {
            "summary": {"type": "string"},
            "recommendation": {
                "anyOf": [
                    recommendation_item_schema(),
                    {"type": "null"}
                ]
            }
        }
    })
}

fn brain_analysis_output_schema() -> Value {
    let concept_enum = json!(CONCEPT_IDS);
    let nullable_string = json!({"anyOf": [{"type": "string"}, {"type": "null"}]});
    let nullable_maturity =
        json!({"anyOf": [{"type": "integer", "minimum": 0, "maximum": 4}, {"type": "null"}]});
    let evidence_paths =
        json!({"type": "array", "maxItems": MAX_EVIDENCE_PATHS, "items": {"type": "string"}});

    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["summary", "concepts", "recommendations"],
        "properties": {
            "summary": {"type": "string"},
            "concepts": {
                "type": "array",
                "minItems": CONCEPT_IDS.len(),
                "maxItems": CONCEPT_IDS.len(),
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["conceptId", "maturity", "rationale", "nextStep", "evidencePaths"],
                    "properties": {
                        "conceptId": {"type": "string", "enum": concept_enum},
                        "maturity": nullable_maturity,
                        "rationale": {"type": "string"},
                        "nextStep": nullable_string,
                        "evidencePaths": evidence_paths
                    }
                }
            },
            "recommendations": {
                "type": "array",
                "maxItems": 5,
                "items": recommendation_item_schema()
            }
        }
    })
}

fn materialize_brain_pages(
    base_dir: &Path,
    pages: &[KnowledgePage],
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let brain_dir = base_dir.join("brain");
    fs::create_dir_all(&brain_dir)
        .map_err(|error| format!("Failed to create Brain temp directory: {error}"))?;
    let mut readonly_files = Vec::with_capacity(pages.len());
    for page in pages {
        let rel = Path::new(&page.id);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("Unsafe Brain knowledge page path: {}", page.id));
        }
        let target = brain_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Failed to prepare Brain page directory: {error}"))?;
        }
        fs::write(&target, page.content.as_bytes())
            .map_err(|error| format!("Failed to write Brain page {}: {error}", page.id))?;
        let mut perms = fs::metadata(&target)
            .map_err(|error| format!("Failed to stat Brain page {}: {error}", page.id))?
            .permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            perms.set_mode(0o444);
        }
        #[cfg(not(unix))]
        {
            perms.set_readonly(true);
        }
        fs::set_permissions(&target, perms)
            .map_err(|error| format!("Failed to mark Brain page read-only: {error}"))?;
        readonly_files.push(target);
    }
    Ok((brain_dir, readonly_files))
}

fn page_priority(page: &KnowledgePage, rubric_pages: &HashSet<&str>) -> u8 {
    if rubric_pages.contains(page.id.as_str()) {
        0
    } else {
        match page.page_type.as_str() {
            "concept" => 1,
            "playbook" => 2,
            "practice" => 3,
            "principle" => 4,
            "implementation-mapping" => 5,
            "reference" => 6,
            _ => 7,
        }
    }
}

fn append_rubric_concept_line(out: &mut String, concept: &RubricConcept) {
    use std::fmt::Write;
    let _ = writeln!(
        out,
        "- `{}` (page: `{}`): 0={}, 1={}, 2={}, 3={}, 4={}",
        concept.concept_id,
        concept.page_id,
        concept.levels.first().map(String::as_str).unwrap_or("0"),
        concept.levels.get(1).map(String::as_str).unwrap_or("1"),
        concept.levels.get(2).map(String::as_str).unwrap_or("2"),
        concept.levels.get(3).map(String::as_str).unwrap_or("3"),
        concept.levels.get(4).map(String::as_str).unwrap_or("4"),
    );
}

fn append_knowledge_index(out: &mut String, pages: &[KnowledgePage]) {
    use std::fmt::Write;
    out.push_str("\n## Brain Knowledge Index\n");
    for page in pages {
        let _ = writeln!(
            out,
            "- `{}` | {} | type={}",
            page.id, page.title, page.page_type
        );
    }
}

fn append_recent_observations(out: &mut String, observations: &[WorkflowObservation]) {
    use std::fmt::Write;
    if observations.is_empty() {
        return;
    }
    out.push_str("\n## Recent Peon Workflow Observations (Optional Context)\n");
    for obs in observations.iter().take(MAX_PROMPT_OBSERVATIONS) {
        let desc: String = obs
            .description
            .chars()
            .take(MAX_OBSERVATION_DESCRIPTION_CHARS)
            .collect();
        let evidence: String = obs
            .evidence
            .chars()
            .take(MAX_OBSERVATION_EVIDENCE_CHARS)
            .collect();
        let _ = writeln!(
            out,
            "- [{} | {}] {} — {}",
            obs.observed_at,
            serde_json::to_string(&obs.kind).unwrap_or_default(),
            desc.replace('\n', " "),
            evidence.replace('\n', " ")
        );
    }
}

fn append_embedded_knowledge_pages(out: &mut String, pages: &[KnowledgePage]) {
    use std::fmt::Write;
    out.push_str("\n## Verified Brain Knowledge Pages\n");
    for page in pages {
        let _ = write!(
            out,
            "\n### `{}` — {} ({})\n{}\n",
            page.id, page.title, page.page_type, page.content
        );
    }
}

fn append_prioritized_knowledge_pages(
    out: &mut String,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    brain_dir: &Path,
    focused_page_id: Option<&str>,
) {
    use std::fmt::Write;
    let rubric_pages: HashSet<&str> = rubric.concepts.iter().map(|c| c.page_id.as_str()).collect();
    let mut prioritized: Vec<&KnowledgePage> = bundle.pages.iter().collect();
    prioritized.sort_by_key(|page| {
        let focused_rank = u8::from(focused_page_id != Some(page.id.as_str()));
        (
            focused_rank,
            page_priority(page, &rubric_pages),
            page.id.as_str(),
        )
    });

    let _ = write!(
        out,
        "\n## Verified Brain Knowledge Pages (Prioritized Within 150 KiB Budget)\n\
         Additional Brain reference pages not embedded below are materialized read-only at `{}` as secondary reference.\n",
        brain_dir.display()
    );
    let mut used_bytes = 0usize;
    for page in prioritized {
        let entry_bytes = page.content.len();
        if used_bytes.saturating_add(entry_bytes) > EMBEDDED_BRAIN_PAGE_BUDGET_BYTES {
            continue;
        }
        used_bytes = used_bytes.saturating_add(entry_bytes);
        let _ = write!(
            out,
            "\n### `{}` — {} ({})\n{}\n",
            page.id, page.title, page.page_type, page.content
        );
    }
}

fn append_knowledge_section(
    out: &mut String,
    profile: NativeProfile,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    materialized_brain_dir: Option<&Path>,
    focused_page_id: Option<&str>,
    include_index_for_claude: bool,
) {
    use std::fmt::Write;
    let Some(brain_dir) = materialized_brain_dir else {
        append_embedded_knowledge_pages(out, &bundle.pages);
        return;
    };
    match profile {
        NativeProfile::Claude => {
            if include_index_for_claude {
                append_knowledge_index(out, &bundle.pages);
            }
            let _ = write!(
                out,
                "\n## Verified Brain Knowledge Directory (Read-Only)\n\
                 Full verified Brain reference Markdown files are mounted read-only at `{}`.\n\
                 Use `Read` on any page ID from the Brain Knowledge Index above when you need deeper guidance.\n",
                brain_dir.display()
            );
        }
        NativeProfile::Codex | NativeProfile::Ollama => {
            append_prioritized_knowledge_pages(out, bundle, rubric, brain_dir, focused_page_id);
        }
    }
}

fn build_prompt(
    profile: NativeProfile,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    observations: &[WorkflowObservation],
    materialized_brain_dir: Option<&Path>,
) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(16 * 1024);
    out.push_str(
        "You are performing a read-only agent-readiness Brain analysis of the repository in your current working directory.\n\
         Rules:\n\
         - Inspect the repository read-only to gather direct evidence for each of the 14 readiness concepts.\n\
         - Do NOT edit files, do NOT run mutating git/shell commands, and do NOT read `.env`, private keys, tokens, or credential files.\n\
         - Rate every one of the 14 concepts using maturity 0..=4 from the rubric below. Use `null` ONLY if a concept genuinely cannot be assessed after inspecting the repository.\n\
         - Return 1 to 5 concrete, highest-impact improvement recommendations (0 only if there are no meaningful gaps). Link each recommendation to 1..=3 canonical `conceptIds`.\n\
         - Use repo-relative POSIX `evidencePaths` (no leading `/`, no `..`, no backslashes).\n\
         - Return ONLY valid JSON matching the required schema.\n\n",
    );

    let _ = write!(
        out,
        "Output limits:\n\
         - Select at most {MAX_EVIDENCE_PATHS} evidencePaths per concept and recommendation, strongest first, with at most {MAX_EVIDENCE_PATH_BYTES} bytes per path.\n\
         - Top-level summary: {MAX_SUMMARY_CHARS} chars.\n\
         - Concept rationale: {MAX_RATIONALE_CHARS} chars; nextStep: {MAX_NEXT_STEP_CHARS} chars.\n\
         - Recommendation title: {MAX_TITLE_CHARS} chars; summary: {MAX_REC_SUMMARY_CHARS} chars; proposedImprovement: {MAX_PROPOSED_IMPROVEMENT_CHARS} chars; expectedBenefit: {MAX_EXPECTED_BENEFIT_CHARS} chars; verificationHint: {MAX_VERIFICATION_HINT_CHARS} chars.\n\n",
    );

    let _ = writeln!(
        out,
        "## Brain Readiness Rubric (`{}` rev {}, bundle `{}`)",
        rubric.id, rubric.revision, bundle.version
    );
    for concept in &rubric.concepts {
        append_rubric_concept_line(&mut out, concept);
    }

    append_knowledge_index(&mut out, &bundle.pages);
    append_recent_observations(&mut out, observations);
    append_knowledge_section(
        &mut out,
        profile,
        bundle,
        rubric,
        materialized_brain_dir,
        None,
        false,
    );

    out
}

fn resolve_focus_target(
    workspace: &WorkspaceCapture,
    snapshot_id: &str,
    concept_id: &str,
) -> Result<FocusTarget, String> {
    if !CONCEPT_IDS.contains(&concept_id) {
        return Err(format!("Unknown readiness concept: {concept_id}"));
    }
    let stored = BrainAnalysisStore::open(&workspace.metadata_root)
        .load()
        .map_err(|error| format!("Failed to read saved readiness snapshots: {error}"))?;
    let snapshot = stored
        .snapshots
        .iter()
        .find(|snap| snap.id == snapshot_id)
        .ok_or_else(|| "Saved readiness snapshot was not found".to_string())?;
    let rating = snapshot
        .concepts
        .iter()
        .find(|concept| concept.concept_id == concept_id)
        .ok_or_else(|| "Selected breakdown area was not found in the saved snapshot".to_string())?;
    let next_step = rating
        .next_step
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "Selected breakdown area has no next step to analyze".to_string())?
        .to_string();

    let existing_recommendations = workspace
        .recommendation_store
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|rec| {
            matches!(
                rec.status,
                super::RecommendationStatus::Proposed
                    | super::RecommendationStatus::Accepted
                    | super::RecommendationStatus::Executing
            )
        })
        .take(MAX_FOCUS_EXISTING_RECS)
        .map(|rec| {
            let title: String = rec
                .title
                .chars()
                .take(MAX_FOCUS_EXISTING_TITLE_CHARS)
                .collect();
            let summary: String = rec
                .summary
                .chars()
                .take(MAX_FOCUS_EXISTING_SUMMARY_CHARS)
                .collect();
            (title, summary)
        })
        .collect();

    Ok(FocusTarget {
        snapshot_id: snapshot.id.clone(),
        concept_id: rating.concept_id.clone(),
        maturity: rating.maturity,
        rationale: rating.rationale.clone(),
        next_step,
        evidence_paths: rating.evidence_paths.clone(),
        existing_recommendations,
    })
}

fn append_focused_finding_section(out: &mut String, focus: &FocusTarget) {
    use std::fmt::Write;
    let _ = writeln!(
        out,
        "## Focused Breakdown Finding (snapshot `{}`)",
        focus.snapshot_id
    );
    let _ = writeln!(out, "- Concept ID: `{}`", focus.concept_id);
    match focus.maturity {
        Some(level) => {
            let _ = writeln!(out, "- Saved maturity: {level} / 4");
        }
        None => out.push_str("- Saved maturity: Unassessed\n"),
    }
    let _ = writeln!(
        out,
        "- Saved rationale: {}",
        focus.rationale.replace('\n', " ")
    );
    let _ = writeln!(
        out,
        "- Saved next step to investigate: {}",
        focus.next_step.replace('\n', " ")
    );
    if !focus.evidence_paths.is_empty() {
        let _ = writeln!(
            out,
            "- Saved evidence paths: {}",
            focus.evidence_paths.join(", ")
        );
    }
}

fn append_existing_recommendations_section(
    out: &mut String,
    existing_recommendations: &[(String, String)],
) {
    use std::fmt::Write;
    if existing_recommendations.is_empty() {
        return;
    }
    out.push_str("\n## Existing Active Recommendations (Avoid Duplicates)\n");
    for (title, summary) in existing_recommendations {
        let _ = writeln!(
            out,
            "- {} — {}",
            title.replace('\n', " "),
            summary.replace('\n', " ")
        );
    }
}

fn build_focused_prompt(
    profile: NativeProfile,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    observations: &[WorkflowObservation],
    materialized_brain_dir: Option<&Path>,
    focus: &FocusTarget,
) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(12 * 1024);
    out.push_str(
        "You are performing a focused read-only agent-readiness Brain analysis on ONE specific breakdown finding in the repository in your current working directory.\n\
         Rules:\n\
         - Inspect the current repository read-only, starting from the cited evidence paths and related files, to verify whether this finding still applies.\n\
         - Do NOT edit files, do NOT run mutating git/shell commands, and do NOT read `.env`, private keys, tokens, or credential files.\n\
         - If the finding is still a concrete, actionable gap that is not already covered by an existing active recommendation below, return ONE concrete, high-precision `recommendation` that includes the focused `conceptId` first in `conceptIds`.\n\
         - If inspection shows the finding is already addressed, superseded, covered by an active recommendation, or not actionable, return `\"recommendation\": null` and explain briefly in `summary`.\n\
         - Use repo-relative POSIX `evidencePaths` (no leading `/`, no `..`, no backslashes).\n\
         - Return ONLY valid JSON matching the required schema.\n\n",
    );

    let _ = write!(
        out,
        "Output limits:\n\
         - Select at most {MAX_EVIDENCE_PATHS} evidencePaths for the recommendation, strongest first, with at most {MAX_EVIDENCE_PATH_BYTES} bytes per path.\n\
         - Top-level summary: {MAX_SUMMARY_CHARS} chars.\n\
         - Recommendation title: {MAX_TITLE_CHARS} chars; summary: {MAX_REC_SUMMARY_CHARS} chars; proposedImprovement: {MAX_PROPOSED_IMPROVEMENT_CHARS} chars; expectedBenefit: {MAX_EXPECTED_BENEFIT_CHARS} chars; verificationHint: {MAX_VERIFICATION_HINT_CHARS} chars.\n\n",
    );

    append_focused_finding_section(&mut out, focus);

    let focused_concept = rubric
        .concepts
        .iter()
        .find(|item| item.concept_id == focus.concept_id);
    if let Some(concept) = focused_concept {
        let _ = writeln!(
            out,
            "\n## Rubric Entry (`{}` rev {}, bundle `{}`)",
            rubric.id, rubric.revision, bundle.version
        );
        append_rubric_concept_line(&mut out, concept);
    }

    append_existing_recommendations_section(&mut out, &focus.existing_recommendations);
    append_recent_observations(&mut out, observations);
    append_knowledge_section(
        &mut out,
        profile,
        bundle,
        rubric,
        materialized_brain_dir,
        focused_concept.map(|item| item.page_id.as_str()),
        true,
    );

    out
}

#[allow(clippy::too_many_arguments)]
fn build_cli_invocation(
    profile: NativeProfile,
    executable: &Path,
    workspace_path: &Path,
    model: &str,
    reasoning_effort: Option<&str>,
    bundle: &KnowledgeBundle,
    rubric: &ReadinessRubric,
    observations: &[WorkflowObservation],
    focus_target: Option<&FocusTarget>,
) -> Result<PreparedCliInvocation, String> {
    let temp_dir = tempfile::Builder::new()
        .prefix("orkworks-brain-analysis-")
        .tempdir()
        .map_err(|error| format!("Failed to create Brain analysis temp directory: {error}"))?;

    let total_page_bytes: usize = bundle.pages.iter().map(|page| page.content.len()).sum();
    let (brain_dir, readonly_files) = if total_page_bytes > EMBEDDED_BRAIN_PAGE_BUDGET_BYTES {
        let (dir, files) = materialize_brain_pages(temp_dir.path(), &bundle.pages)?;
        (Some(dir), files)
    } else {
        (None, Vec::new())
    };

    let schema_value = if focus_target.is_some() {
        focused_brain_analysis_output_schema()
    } else {
        brain_analysis_output_schema()
    };
    let schema_json = serde_json::to_string(&schema_value)
        .map_err(|error| format!("Failed to serialize Brain analysis schema: {error}"))?;
    let prompt = match focus_target {
        Some(focus) => build_focused_prompt(
            profile,
            bundle,
            rubric,
            observations,
            brain_dir.as_deref(),
            focus,
        ),
        None => build_prompt(profile, bundle, rubric, observations, brain_dir.as_deref()),
    };

    let mut command = Command::new(executable);
    crate::providers::set_inference_environment(&mut command);
    command.current_dir(workspace_path);

    match profile {
        NativeProfile::Codex => {
            let schema_path = temp_dir.path().join("brain-analysis-schema.json");
            fs::write(&schema_path, schema_json.as_bytes())
                .map_err(|error| format!("Failed to write Codex output schema: {error}"))?;
            command
                .arg("exec")
                .arg("--ephemeral")
                .arg("--skip-git-repo-check")
                .args(["--sandbox", "read-only"])
                .arg("-C")
                .arg(workspace_path)
                .args(["--model", model])
                .args(["--color", "never"])
                .args(["--config", "approval_policy=\"never\""])
                .args(["--config", "web_search=\"disabled\""])
                .args(["--config", "mcp_servers={}"])
                .args(["--config", "features.apps=false"])
                .args(["--config", "features.plugins=false"])
                .args(["--config", "features.multi_agent=false"]);
            if let Some(effort) = reasoning_effort {
                command.args([
                    "--config",
                    &format!("model_reasoning_effort={}", json!(effort)),
                ]);
            }
            command
                .arg("--output-schema")
                .arg(&schema_path)
                .arg("--json")
                .arg("-");
        }
        NativeProfile::Claude => {
            command.arg("-p").args(["--model", model]);
            if let Some(effort) = reasoning_effort {
                command.args(["--effort", effort]);
            }
            // Do not pass --strict-mcp-config: Claude rejects it when a managed
            // MCP policy file exists, which would break ADR 0054 / ADR 0133.
            command
                .args(["--tools", "Read,Glob,Grep"])
                .args(["--permission-mode", "dontAsk"])
                .args(["--output-format", "json"])
                .arg("--json-schema")
                .arg(&schema_json)
                .arg("--no-session-persistence");
            if let Some(dir) = &brain_dir {
                command.arg("--add-dir").arg(dir);
            }
        }
        NativeProfile::Ollama => {
            return Err(UNSUPPORTED_PROVIDER_REASON.into());
        }
    }

    Ok(PreparedCliInvocation {
        command,
        prompt,
        #[cfg(test)]
        brain_dir,
        _temp_files: RunTempFiles {
            temp_dir: Some(temp_dir),
            readonly_files,
        },
    })
}

fn strip_json_fences(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let rest = rest
            .strip_prefix("json")
            .or_else(|| rest.strip_prefix("JSON"))
            .unwrap_or(rest);
        let rest = rest.trim_start_matches(['\r', '\n']);
        if let Some(body) = rest.strip_suffix("```") {
            return body.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn extract_agent_message_text(item: &Value) -> Option<String> {
    if let Some(text) = item.get("text").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return Some(text.to_string());
        }
    }
    if let Some(parts) = item.get("content").and_then(Value::as_array) {
        let joined: String = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if !joined.trim().is_empty() {
            return Some(joined);
        }
    }
    None
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn fixture_codex_output(stdout: &str) -> Result<String, String> {
    extract_codex_output(stdout)
}

fn extract_completed_agent_message(event: &Value) -> Option<String> {
    let item = event.get("item")?;
    (item.get("type").and_then(Value::as_str) == Some("agent_message"))
        .then(|| extract_agent_message_text(item))
        .flatten()
}

fn extract_codex_output(stdout: &str) -> Result<String, String> {
    let mut last_message: Option<String> = None;
    let mut turn_failed = false;

    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("turn.failed") => {
                turn_failed = true;
            }
            Some("item.completed") => {
                if let Some(text) = extract_completed_agent_message(&event) {
                    last_message = Some(text);
                }
            }
            _ => {}
        }
    }

    if turn_failed {
        return Err("Codex Brain analysis failed to complete its turn".into());
    }
    if let Some(message) = last_message {
        return Ok(strip_json_fences(&message));
    }
    Err("Codex returned no structured Brain analysis output".into())
}

fn extract_claude_output(stdout: &str) -> Result<String, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("Claude Code returned no output".into());
    }
    let value: Value = serde_json::from_str(trimmed)
        .or_else(|_| {
            trimmed
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .ok_or_else(|| serde_json::Error::io(std::io::Error::other("empty output")))
                .and_then(serde_json::from_str)
        })
        .map_err(|_| "Claude Code returned invalid JSON output".to_string())?;

    if value.get("is_error").and_then(Value::as_bool) == Some(true) {
        return Err("Claude Code reported an error during Brain analysis".into());
    }
    if value.get("type").and_then(Value::as_str) == Some("result")
        && value
            .get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|sub| sub != "success")
    {
        return Err("Claude Code did not complete Brain analysis successfully".into());
    }

    for key in ["structured_output", "structuredOutput", "result"] {
        if let Some(field) = value.get(key) {
            match field {
                Value::Object(_) => {
                    return serde_json::to_string(field)
                        .map_err(|_| "Failed to encode Claude Code structured output".into());
                }
                Value::String(text) if !text.trim().is_empty() => {
                    return Ok(strip_json_fences(text));
                }
                _ => {}
            }
        }
    }

    Err("Claude Code returned no structured Brain analysis output".into())
}

fn classify_cli_failure(
    profile: NativeProfile,
    stderr: &str,
    stdout: &str,
    exit_code: Option<i32>,
) -> String {
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    let label = profile.label();
    let reason = if combined.contains("timed out") || combined.contains("timeout") {
        "timed out"
    } else if combined.contains("unauthorized")
        || combined.contains("not logged in")
        || combined.contains("authentication")
        || combined.contains("invalid api key")
    {
        "authentication failed"
    } else if combined.contains("rate limit") || combined.contains("429") {
        "rate limited"
    } else if combined.contains("quota") || combined.contains("credit balance") {
        "quota exceeded"
    } else if combined.contains("model not found") || combined.contains("unknown model") {
        "selected model is unavailable"
    } else {
        "failed"
    };
    match exit_code {
        Some(code) => format!("{label} Brain analysis {reason} (exit {code})"),
        None => format!("{label} Brain analysis {reason}"),
    }
}

fn workspace_key(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn utc_day_string() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

fn unavailable(reason: impl Into<String>) -> BrainAnalysisAdmission {
    BrainAnalysisAdmission {
        outcome: "unavailable".into(),
        run_id: None,
        reason: Some(reason.into()),
        blocked_reason: None,
    }
}

fn privacy_blocked(
    reason: TaskmasterPrivacyBlockReason,
    purpose: Purpose,
) -> BrainAnalysisAdmission {
    BrainAnalysisAdmission {
        outcome: "blocked".into(),
        run_id: None,
        reason: Some(reason.user_message(purpose).into()),
        blocked_reason: Some(reason.code().into()),
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
pub(crate) use tests::codex_fixture_command;

#[cfg(test)]
mod tests {
    #[cfg(all(windows, target_arch = "x86_64"))]
    mod windows_candidate_fixtures {
        include!("brain_analysis/windows_candidate_fixtures.rs");
    }

    use super::*;
    use crate::taskmaster::{
        brain_analysis_store::{ConceptRating, DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY},
        knowledge::test_support::{activation, bundle_value, TEST_PUBLIC_KEY},
        readiness_rubric::CONCEPT_IDS,
        runtime::{TaskmasterRuntime, TaskmasterSelection, TaskmasterSettings},
    };
    use crate::workflow_observations::{
        Impact, ObservationCandidate, ObservationKind, ObservationOrigin,
    };
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::time::{Duration, Instant};

    fn make_signed_bundle(
        version: &str,
        sequence: u64,
        extra_pages: Vec<(&str, &str, &str, String)>,
    ) -> serde_json::Value {
        let mut bundle = bundle_value("valid-activation.json");
        bundle["formatVersion"] = serde_json::json!(2);
        bundle["version"] = serde_json::json!(version);
        bundle["sequence"] = serde_json::json!(sequence);
        bundle["capabilities"] =
            serde_json::json!(["taskmaster-assessment-v1", "taskmaster-readiness-v1"]);
        let mut pages = bundle["pages"].as_array().cloned().unwrap_or_default();
        for (id, title, page_type, content) in extra_pages {
            let sha = hex::encode(Sha256::digest(content.as_bytes()));
            pages.push(serde_json::json!({
                "id": id,
                "title": title,
                "type": page_type,
                "status": "active",
                "content": content,
                "sha256": sha,
                "relatedIds": []
            }));
        }
        let first_id = pages[0]["id"].as_str().unwrap().to_string();
        let first_sha = pages[0]["sha256"].as_str().unwrap().to_string();
        bundle["pages"] = serde_json::Value::Array(pages);
        bundle["readinessRubric"] = serde_json::json!({
            "id": "brain-agent-readiness",
            "revision": sequence,
            "concepts": CONCEPT_IDS.iter().map(|id| {
                serde_json::json!({
                    "conceptId": id,
                    "pageId": first_id,
                    "pageSha256": first_sha,
                    "levels": ["Implicit", "Discoverable", "Usable", "Integrated", "Adaptive"]
                })
            }).collect::<Vec<_>>()
        });
        bundle
    }

    fn valid_analysis_json(maturities: &[Option<u8>], rec_title: &str) -> String {
        serde_json::json!({
            "summary": "Repository has solid agent docs and can strengthen verification scripts.",
            "concepts": CONCEPT_IDS.iter().zip(maturities.iter()).map(|(id, maturity)| {
                serde_json::json!({
                    "conceptId": id,
                    "maturity": maturity,
                    "rationale": format!("Inspected repository evidence for {id}."),
                    "nextStep": format!("Strengthen {id} coverage."),
                    "evidencePaths": ["AGENTS.md"]
                })
            }).collect::<Vec<_>>(),
            "recommendations": [
                {
                    "title": rec_title,
                    "summary": "Add a single deterministic verification entrypoint.",
                    "proposedImprovement": "Create scripts/verify.sh and document it in AGENTS.md so agents can verify changes reliably.",
                    "expectedBenefit": "Reduces guesswork and missed test failures.",
                    "targetSurface": "tooling",
                    "priority": "high",
                    "conceptIds": ["verification", "feedback-loops"],
                    "evidencePaths": ["AGENTS.md"],
                    "verificationHint": "Run bash scripts/verify.sh and confirm exit code 0."
                }
            ]
        })
        .to_string()
    }

    fn init_git_repo(dir: &Path) -> String {
        let repo = git2::Repository::init(dir).unwrap();
        fs::write(dir.join("AGENTS.md"), "# Agent Guide\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("AGENTS.md")).unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let oid = repo
            .commit(Some("HEAD"), &sig, &sig, "initial commit", &tree, &[])
            .unwrap();
        oid.to_string()
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) -> String {
        let repo = git2::Repository::open(dir).unwrap();
        fs::write(dir.join(name), content).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(name)).unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        let oid = repo
            .commit(Some("HEAD"), &sig, &sig, message, &tree, &[&parent])
            .unwrap();
        oid.to_string()
    }

    fn setup_runtime_with_bundle(
        runtime_root: &Path,
        provider: &str,
        model: &str,
        background_enabled: bool,
        bundle_version: &str,
        sequence: u64,
    ) {
        let runtime = TaskmasterRuntime::open_fixture(runtime_root.to_path_buf());
        let bundle = make_signed_bundle(bundle_version, sequence, vec![]);
        runtime
            .activate_knowledge(&activation(bundle, false))
            .unwrap();
        let mut settings = TaskmasterSettings::default();
        settings.enabled = true;
        settings.background_brain_analysis = background_enabled;
        settings.selection = Some(TaskmasterSelection {
            provider: provider.into(),
            model: model.into(),
            reasoning_effort: Some("medium".into()),
            ollama_base_url: None,
        });
        runtime.replace_settings(settings).unwrap();
    }

    fn test_state(workspace: &Path) -> Arc<AppState> {
        let state = crate::test_support::test_app_state_with_workspace(workspace);
        state
            .brain_analysis
            .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.to_string()));
        state
    }

    async fn wait_for_run_terminal(
        state: &AppState,
        runtime_root: &Path,
        timeout: Duration,
    ) -> BrainAnalysisStatusResponse {
        let deadline = Instant::now() + timeout;
        loop {
            let status = state.brain_analysis.status(state, runtime_root);
            if status
                .run
                .as_ref()
                .is_some_and(|run| run.state != BrainAnalysisRunState::Running)
            {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for Brain analysis run to finish; last status: {status:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn run_lane_fixture() -> (tempfile::TempDir, Arc<AppState>, PathBuf, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-5", 1);
        let payload = dir.path().join("synthetic.jsonl");
        fs::write(
            &payload,
            format!(
                "{}\n{}\n",
                json!({"type":"item.completed","item":{"type":"agent_message","text":valid_analysis_json(&[Some(3); 14], "Run lane witness")}}),
                json!({"type":"turn.completed"}),
            ),
        )
        .unwrap();
        let marker = dir.path().join("stub-launches");
        let stub = dir.path().join("harmless-codex");
        crate::test_support::write_test_executable(
            &stub,
            &format!(
                "#!/bin/sh\nset -eu\ncat > /dev/null\nprintf 'launch\\n' >> '{}'\ncat '{}'\n",
                marker.display(),
                payload.display(),
            ),
        );
        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);
        state
            .brain_analysis
            .set_test_timeout(Some(Duration::from_secs(10)));
        (dir, state, workspace, runtime_root, marker)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    async fn wait_for_run_registry_idle(manager: &BrainAnalysisManager, path: &Path, root: &Path) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while manager.retention_preview_generation(path, root).is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("ordinary run registry did not settle");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn run_lane_graph_bytes(
        root: &Path,
    ) -> std::collections::BTreeMap<std::ffi::OsString, Option<Vec<u8>>> {
        fs::read_dir(root.join("recommendations"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                let bytes = if kind.is_file() {
                    Some(fs::read(entry.path()).unwrap())
                } else {
                    assert!(kind.is_dir());
                    assert_eq!(fs::read_dir(entry.path()).unwrap().count(), 0);
                    None
                };
                (entry.file_name(), bytes)
            })
            .collect()
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn install_publication_fixture_lease(state: &AppState) -> PathBuf {
        let mut workspace = state.workspace.lock().unwrap();
        let selected = workspace.as_mut().unwrap();
        let root = selected.metadata.root_path();
        selected.lease = Some(Arc::new(WorkspaceLease::acquire(&root).unwrap()));
        root
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn publication_custody_releases_before_first_poll() {
        let (_dir, state, workspace, runtime_root, marker) = run_lane_fixture();
        let root = install_publication_fixture_lease(&state);
        let manager = &state.brain_analysis;
        let (task, mut submitted) = tokio::sync::oneshot::channel();
        *manager.test_run_observer.lock().unwrap() = Some(TestRunObserver {
            task,
            publication: None,
        });
        assert_eq!(
            manager.trigger_manual(state.clone(), runtime_root).outcome,
            "started"
        );
        // Submission and abort happen on this runtime thread before any await.
        let task = submitted.try_recv().unwrap();
        assert_eq!(
            manager.retention_preview_generation(&workspace, &root),
            None
        );
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(!marker.exists());
        let retired = state.workspace.lock().unwrap().take();
        drop(retired);
        drop(WorkspaceLease::acquire(&root).unwrap());
        assert!(manager
            .retention_preview_generation(&workspace, &root)
            .is_some());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    async fn witness_publication_custody(replace_lease: bool) {
        const WAIT: Duration = Duration::from_secs(15);
        let (dir, state, workspace, runtime_root, marker) = run_lane_fixture();
        let root = install_publication_fixture_lease(&state);
        let manager = &state.brain_analysis;
        let (task, mut submitted) = tokio::sync::oneshot::channel();
        let (started, worker_started) = tokio::sync::oneshot::channel();
        let (resume, worker_resume) = std::sync::mpsc::channel();
        let (settled, worker_settled) = tokio::sync::oneshot::channel();
        *manager.test_run_observer.lock().unwrap() = Some(TestRunObserver {
            task,
            publication: Some(TestPublicationPause {
                started,
                resume: worker_resume,
                settled,
            }),
        });
        assert_eq!(
            manager.trigger_manual(state.clone(), runtime_root).outcome,
            "started"
        );
        let task = submitted.try_recv().unwrap();
        tokio::time::timeout(WAIT, worker_started)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&marker).unwrap(), b"launch\n");
        let store = BrainAnalysisStore::open(&root);
        let report_before = fs::read(store.path()).unwrap();
        let graph_before = run_lane_graph_bytes(&root);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());

        if replace_lease {
            // Isolate the lease check while keeping path, instance and root current.
            let replacement_root = dir.path().join("replacement");
            fs::create_dir(&replacement_root).unwrap();
            let replacement = Arc::new(WorkspaceLease::acquire(&replacement_root).unwrap());
            let original = state
                .workspace
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .lease
                .replace(replacement);
            drop(original);
        } else {
            let retiring_state = state.clone();
            let retirement = tokio::task::spawn_blocking(move || {
                let retired = retiring_state.workspace.lock().unwrap().take().unwrap();
                retiring_state
                    .brain_analysis
                    .cancel_and_drain(&retired.path, retired.workflow_observations.instance_id());
                drop(retired);
            });
            tokio::time::timeout(WAIT, retirement)
                .await
                .unwrap()
                .unwrap();
            assert!(state.workspace.lock().unwrap().is_none());
        }
        let preview_refused = manager
            .retention_preview_generation(&workspace, &root)
            .is_none();
        let contention = WorkspaceLease::acquire(&root)
            .err()
            .map(|error| error.kind());
        resume.send(()).unwrap();
        tokio::time::timeout(WAIT, worker_settled)
            .await
            .unwrap()
            .unwrap();

        assert!(
            fs::read(store.path()).unwrap() == report_before,
            "retired publisher changed the report",
        );
        assert!(
            run_lane_graph_bytes(&root) == graph_before,
            "retired publisher changed the recommendation graph",
        );
        assert!(preview_refused, "paused publisher lost registry custody");
        assert_eq!(contention, Some(std::io::ErrorKind::WouldBlock));
        assert!(manager
            .retention_preview_generation(&workspace, &root)
            .is_some());
        drop(WorkspaceLease::acquire(&root).unwrap());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn publication_custody_survives_outer_abort_and_retirement() {
        witness_publication_custody(false).await;
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn publication_custody_rejects_replaced_lease_without_cancellation() {
        witness_publication_custody(true).await;
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn publication_custody_releases_after_success() {
        let (_dir, state, workspace, runtime_root, marker) = run_lane_fixture();
        let root = install_publication_fixture_lease(&state);
        let manager = &state.brain_analysis;
        assert_eq!(
            manager
                .trigger_manual(state.clone(), runtime_root.clone())
                .outcome,
            "started"
        );
        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(15)).await;
        assert_eq!(status.run.unwrap().state, BrainAnalysisRunState::Succeeded);
        assert_eq!(fs::read(&marker).unwrap(), b"launch\n");
        wait_for_run_registry_idle(manager, &workspace, &root).await;
        let retired = state.workspace.lock().unwrap().take().unwrap();
        drop(retired);
        drop(WorkspaceLease::acquire(&root).unwrap());
    }

    // Synthetic-only admission uses the exact registry lock that registers
    // actual runs. The worker's strong ownership retains it without Drop I/O.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn reserve_run_lane(
        manager: &BrainAnalysisManager,
        path: &Path,
        root: &Path,
    ) -> Option<Arc<RetentionRunLane>> {
        let mut registry = manager.runs.try_lock().ok()?;
        if registry.retention_lane.upgrade().is_some()
            || registry.has_unsettled_run(path, root)
            || registry.preview_generation == u64::MAX
        {
            return None;
        }
        let lane = Arc::new(RetentionRunLane {
            workspace_path: path.to_path_buf(),
            metadata_root: root.to_path_buf(),
        });
        registry.retention_lane = Arc::downgrade(&lane);
        Some(lane)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    async fn assert_lane_manual_refusal(
        state: &Arc<AppState>,
        runtime_root: &Path,
        workspace: &Path,
        root: &Path,
    ) {
        let manager = &state.brain_analysis;
        let denied = manager.trigger_manual(state.clone(), runtime_root.to_path_buf());
        if denied.outcome == "started" {
            // A misbehaving build may admit, but only the harmless fixture.
            manager.cancel(state, workspace);
            wait_for_run_registry_idle(manager, workspace, root).await;
        }
        assert_eq!(
            denied.outcome, "unavailable",
            "held run lane must refuse actual manual admission"
        );
        assert_eq!(
            denied.reason.as_deref(),
            Some("Brain report custody is temporarily busy")
        );
        assert!(denied.run_id.is_none() && denied.blocked_reason.is_none());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn retention_run_lane_blocks_real_admission_without_effects_and_allows_retry() {
        let (dir, state, workspace, runtime_root, marker) = run_lane_fixture();
        let manager = &state.brain_analysis;
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let store = BrainAnalysisStore::open(&root);
        // Both keys differ: an independent reservation must not refuse the actual run.
        let unrelated = reserve_run_lane(
            manager,
            &dir.path().join("other-repo"),
            &dir.path().join("other-root"),
        )
        .unwrap();
        assert_eq!(
            manager
                .trigger_manual(state.clone(), runtime_root.clone())
                .outcome,
            "started"
        );
        let old = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(old.run.unwrap().state, BrainAnalysisRunState::Succeeded);
        wait_for_run_registry_idle(manager, &workspace, &root).await;
        drop(unrelated);
        let mut saved = store.load().unwrap();
        assert_eq!(saved.snapshots.len(), 1);
        assert!(!saved.snapshots[0].recommendation_ids.is_empty());
        let old_start = (chrono::Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
        let old_completion = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
        let prior_run = saved.current_run.as_mut().unwrap();
        prior_run.started_at = old_start.clone();
        prior_run.completed_at = Some(old_completion.clone());
        saved.snapshots[0].started_at = old_start;
        saved.snapshots[0].completed_at = old_completion;
        fs::write(store.path(), serde_json::to_vec_pretty(&saved).unwrap()).unwrap();
        let new_head = commit_file(&workspace, "new.txt", "synthetic", "changed head");
        assert_ne!(
            saved.snapshots[0].git_head.as_deref(),
            Some(new_head.as_str())
        );
        let report_before = fs::read(store.path()).unwrap();
        let graph_before = run_lane_graph_bytes(&root);
        assert!(graph_before.values().any(Option::is_some));
        let launches_before = fs::read(&marker).unwrap();
        assert_eq!(launches_before, b"launch\n");
        let usage_path = runtime_root.join("brain-analysis-usage.json");
        let usage_lock = runtime_root.join("brain-analysis-usage.lock");
        assert!(!usage_path.exists() && !usage_lock.exists());
        let generation = manager
            .retention_preview_generation(&workspace, &root)
            .unwrap();

        let caller = reserve_run_lane(manager, &workspace, &root).unwrap();
        let worker = caller.clone();
        drop(caller);
        assert_lane_manual_refusal(&state, &runtime_root, &workspace, &root).await;
        assert!(reserve_run_lane(
            manager,
            &dir.path().join("other-repo"),
            &dir.path().join("other-root")
        )
        .is_none());
        let denied_background =
            manager.maybe_trigger_background(state.clone(), runtime_root.clone());
        if matches!(denied_background, BackgroundTriggerOutcome::Started { .. }) {
            manager.cancel(&state, &workspace);
            wait_for_run_registry_idle(manager, &workspace, &root).await;
        }
        assert_eq!(denied_background, BackgroundTriggerOutcome::Blocked);
        let observed_started =
            manager.observe_workspace_git_head(state.clone(), runtime_root.clone());
        if observed_started {
            manager.cancel(&state, &workspace);
            wait_for_run_registry_idle(manager, &workspace, &root).await;
        }
        assert!(!observed_started);
        assert!(!manager
            .observed_background_inputs
            .lock()
            .unwrap()
            .contains_key(&workspace_key(&workspace)));
        {
            let registry = manager.runs.lock().unwrap();
            assert!(registry.active.is_empty() && registry.in_flight.is_empty());
            assert_eq!(registry.preview_generation, generation);
        }
        assert_eq!(fs::read(store.path()).unwrap(), report_before);
        assert_eq!(run_lane_graph_bytes(&root), graph_before);
        assert_eq!(fs::read(&marker).unwrap(), launches_before);
        assert!(!usage_path.exists() && !usage_lock.exists());

        drop(worker);
        // Independently exercise both matching keys at the actual admission gate.
        let alternate_path = dir.path().join("other-repo");
        let alternate_root = dir.path().join("other-root");
        for (path, metadata) in [(&workspace, &alternate_root), (&alternate_path, &root)] {
            let reservation = reserve_run_lane(manager, path, metadata).unwrap();
            assert_lane_manual_refusal(&state, &runtime_root, &workspace, &root).await;
            drop(reservation);
        }
        assert_eq!(fs::read(store.path()).unwrap(), report_before);
        assert_eq!(run_lane_graph_bytes(&root), graph_before);
        assert_eq!(fs::read(&marker).unwrap(), launches_before);
        assert!(!usage_path.exists() && !usage_lock.exists());
        // The same new HEAD really was admissible; no cooldown or latched false result.
        assert!(manager.observe_workspace_git_head(state.clone(), runtime_root.clone()));
        let background =
            wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            background.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert!(!background.run.as_ref().unwrap().is_manual);
        assert_eq!(background.snapshots.len(), 2);
        assert_eq!(
            background
                .latest_snapshot
                .as_ref()
                .unwrap()
                .git_head
                .as_deref(),
            Some(new_head.as_str())
        );
        let usage: Value = serde_json::from_slice(&fs::read(&usage_path).unwrap()).unwrap();
        assert_eq!(usage["count"], 1);
        wait_for_run_registry_idle(manager, &workspace, &root).await;
        let usage_before_manual = fs::read(&usage_path).unwrap();
        assert_eq!(
            manager
                .trigger_manual(state.clone(), runtime_root.clone())
                .outcome,
            "started"
        );
        let manual = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            manual.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert!(manual.run.as_ref().unwrap().is_manual);
        wait_for_run_registry_idle(manager, &workspace, &root).await;
        assert_eq!(fs::read(usage_path).unwrap(), usage_before_manual);
        assert_eq!(fs::read(marker).unwrap(), b"launch\nlaunch\nlaunch\n");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn retention_run_lane_refuses_active_and_cancelled_but_draining_registry() {
        let (dir, state, workspace, runtime_root, marker) = run_lane_fixture();
        let manager = &state.brain_analysis;
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let other_path = dir.path().join("other-repo");
        let other_root = dir.path().join("other-root");
        // Contended registry refusal must not wait; release even on regression.
        let lock = manager.runs.lock().unwrap();
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let (path, metadata) = (&workspace, &root);
            scope.spawn(move || {
                let _ = tx.send(reserve_run_lane(manager, path, metadata).is_none());
            });
            let result = rx.recv_timeout(Duration::from_secs(5));
            drop(lock);
            assert_eq!(result, Ok(true));
        });
        // No await before cancel: the ordinary current-thread task cannot settle yet.
        let started = manager.trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(started.outcome, "started");
        assert!(reserve_run_lane(manager, &workspace, &root).is_none());
        assert!(reserve_run_lane(manager, &workspace, &other_root).is_none());
        assert!(reserve_run_lane(manager, &other_path, &root).is_none());
        drop(reserve_run_lane(manager, &other_path, &other_root).unwrap());
        assert!(manager.cancel(&state, &workspace).cancelled);
        {
            let registry = manager.runs.lock().unwrap();
            assert!(registry.active.is_empty());
            assert_eq!(registry.in_flight.len(), 1);
        }
        assert!(reserve_run_lane(manager, &workspace, &other_root).is_none());
        assert!(reserve_run_lane(manager, &other_path, &root).is_none());
        let store = BrainAnalysisStore::open(&root);
        let before = fs::read(store.path()).unwrap();
        assert_eq!(
            store.load().unwrap().current_run.unwrap().state,
            BrainAnalysisRunState::Cancelled
        );
        wait_for_run_registry_idle(manager, &workspace, &root).await;
        let reservation = reserve_run_lane(manager, &workspace, &root).unwrap();
        drop(reservation);
        assert_eq!(fs::read(store.path()).unwrap(), before);
        assert!(!marker.exists());
        assert!(!runtime_root.join("brain-analysis-usage.json").exists());
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn codex_fixture_command(tool: &Path, workspace: &Path) -> (Command, impl Sized) {
        let bundle: KnowledgeBundle =
            serde_json::from_value(make_signed_bundle("brain-5", 1, vec![])).unwrap();
        let fixture = build_cli_invocation(
            NativeProfile::Codex,
            tool,
            workspace,
            "gpt-5.4",
            Some("medium"),
            &bundle,
            bundle.readiness_rubric.as_ref().unwrap(),
            &[],
            None,
        )
        .unwrap();
        (fixture.command, fixture._temp_files)
    }

    #[test]
    fn codex_command_builds_read_only_sandbox_argv_cwd_and_schema() {
        let workspace = tempfile::tempdir().unwrap();
        let bundle_val = make_signed_bundle("brain-5", 1, vec![]);
        let bundle: KnowledgeBundle = serde_json::from_value(bundle_val).unwrap();
        let rubric = bundle.readiness_rubric.clone().unwrap();

        let prepared = build_cli_invocation(
            NativeProfile::Codex,
            Path::new("/usr/local/bin/codex"),
            workspace.path(),
            "gpt-5.4",
            Some("medium"),
            &bundle,
            &rubric,
            &[],
            None,
        )
        .unwrap();

        assert_eq!(prepared.command.get_program(), "/usr/local/bin/codex");
        let args: Vec<String> = prepared
            .command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "exec");
        assert!(args.contains(&"--ephemeral".to_string()));
        assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-C" && Path::new(&w[1]) == workspace.path()));
        assert!(args.windows(2).any(|w| w == ["--model", "gpt-5.4"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--config", "model_reasoning_effort=\"medium\""]));
        assert!(args.contains(&"--json".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("-"));
        assert!(!args.iter().any(|a| a.contains("model_catalog_json")));

        let schema_idx = args
            .iter()
            .position(|a| a == "--output-schema")
            .expect("codex must receive --output-schema");
        let schema_path = PathBuf::from(&args[schema_idx + 1]);
        assert!(schema_path.exists());
        let schema: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&schema_path).unwrap()).unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert!(prepared.brain_dir.is_none());
        assert!(prepared.prompt.contains("brain-agent-readiness"));

        drop(prepared);
        assert!(
            !schema_path.exists(),
            "temp schema file must be cleaned up on drop"
        );
    }

    #[test]
    fn brain_analysis_prompt_and_schema_describe_output_bounds() {
        let bundle: KnowledgeBundle =
            serde_json::from_value(make_signed_bundle("brain-5", 1, vec![])).unwrap();
        let rubric = bundle.readiness_rubric.as_ref().unwrap();
        let prompt = build_prompt(NativeProfile::Codex, &bundle, rubric, &[], None);
        for guidance in [
            "summary: 1000 chars",
            "rationale: 1000 chars",
            "nextStep: 500 chars",
            "title: 160 chars",
            "summary: 600 chars",
            "proposedImprovement: 1500 chars",
            "expectedBenefit: 400 chars",
            "verificationHint: 400 chars",
            "at most 8 evidencePaths",
            "512 bytes per path",
        ] {
            assert!(prompt.contains(guidance), "missing guidance: {guidance}");
        }
        let schema = brain_analysis_output_schema();
        for collection in ["concepts", "recommendations"] {
            assert_eq!(
                schema["properties"][collection]["items"]["properties"]["evidencePaths"]
                    ["maxItems"],
                8
            );
        }

        let focus = FocusTarget {
            snapshot_id: "snap-1".into(),
            concept_id: "context-discovery".into(),
            maturity: Some(2),
            rationale: "Needs clearer entrypoints.".into(),
            next_step: "Link README quick start.".into(),
            evidence_paths: vec!["README.md".into()],
            existing_recommendations: Vec::new(),
        };
        let focused_prompt =
            build_focused_prompt(NativeProfile::Codex, &bundle, rubric, &[], None, &focus);
        for guidance in [
            "summary: 1000 chars",
            "title: 160 chars",
            "summary: 600 chars",
            "proposedImprovement: 1500 chars",
            "expectedBenefit: 400 chars",
            "verificationHint: 400 chars",
            "at most 8 evidencePaths",
            "512 bytes per path",
        ] {
            assert!(
                focused_prompt.contains(guidance),
                "missing focused guidance: {guidance}"
            );
        }
        let focused_schema = focused_brain_analysis_output_schema();
        assert_eq!(
            focused_schema["properties"]["recommendation"]["anyOf"][0]["properties"]
                ["evidencePaths"]["maxItems"],
            8
        );
    }

    #[test]
    fn claude_command_builds_read_only_tools_argv_cwd_and_schema() {
        let workspace = tempfile::tempdir().unwrap();
        let bundle_val = make_signed_bundle("brain-5", 1, vec![]);
        let bundle: KnowledgeBundle = serde_json::from_value(bundle_val).unwrap();
        let rubric = bundle.readiness_rubric.clone().unwrap();

        let prepared = build_cli_invocation(
            NativeProfile::Claude,
            Path::new("/usr/local/bin/claude"),
            workspace.path(),
            "claude-sonnet-4-5",
            Some("high"),
            &bundle,
            &rubric,
            &[],
            None,
        )
        .unwrap();

        assert_eq!(prepared.command.get_program(), "/usr/local/bin/claude");
        assert_eq!(prepared.command.get_current_dir(), Some(workspace.path()));
        let args: Vec<String> = prepared
            .command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-p".to_string()));
        assert!(args
            .windows(2)
            .any(|w| w == ["--model", "claude-sonnet-4-5"]));
        assert!(args.windows(2).any(|w| w == ["--effort", "high"]));
        assert!(args.windows(2).any(|w| w == ["--tools", "Read,Glob,Grep"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--permission-mode", "dontAsk"]));
        assert!(args.windows(2).any(|w| w == ["--output-format", "json"]));
        assert!(args.contains(&"--no-session-persistence".to_string()));
        assert!(
            !args.contains(&"--strict-mcp-config".to_string()),
            "Claude Code must honor managed MCP policies per ADR 0054 / ADR 0133"
        );

        let schema_idx = args
            .iter()
            .position(|a| a == "--json-schema")
            .expect("claude must receive --json-schema");
        let schema: serde_json::Value = serde_json::from_str(&args[schema_idx + 1]).unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert!(prepared.brain_dir.is_none());
    }

    #[test]
    fn large_brain_bundle_materializes_read_only_dir_and_respects_150k_budget() {
        let workspace = tempfile::tempdir().unwrap();
        let big_concept = format!("# Concept Guide\n{}", "A".repeat(45 * 1024));
        let big_practice = format!("# Practice Guide\n{}", "B".repeat(45 * 1024));
        let big_ref_1 = format!("# Reference 1\n{}", "C".repeat(45 * 1024));
        let big_ref_2 = format!("# Reference 2\n{}", "D".repeat(45 * 1024));
        let bundle_val = make_signed_bundle(
            "brain-5-large",
            2,
            vec![
                (
                    "concepts/verification.md",
                    "Verification",
                    "concept",
                    big_concept,
                ),
                ("practices/tdd.md", "TDD", "practice", big_practice),
                (
                    "reference/large-1.md",
                    "Large Ref 1",
                    "reference",
                    big_ref_1,
                ),
                (
                    "reference/large-2.md",
                    "Large Ref 2",
                    "reference",
                    big_ref_2,
                ),
            ],
        );
        let bundle: KnowledgeBundle = serde_json::from_value(bundle_val).unwrap();
        let rubric = bundle.readiness_rubric.clone().unwrap();

        let claude = build_cli_invocation(
            NativeProfile::Claude,
            Path::new("/usr/local/bin/claude"),
            workspace.path(),
            "claude-sonnet-4-5",
            None,
            &bundle,
            &rubric,
            &[],
            None,
        )
        .unwrap();
        let claude_brain_dir = claude
            .brain_dir
            .clone()
            .expect("large bundle must materialize temp brain dir for Claude");
        assert!(claude_brain_dir.join("concepts/verification.md").exists());
        assert!(claude_brain_dir.join("reference/large-2.md").exists());
        let claude_args: Vec<String> = claude
            .command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(claude_args
            .windows(2)
            .any(|w| w[0] == "--add-dir" && Path::new(&w[1]) == claude_brain_dir.as_path()));
        drop(claude);
        assert!(
            !claude_brain_dir.exists(),
            "materialized brain dir must be removed on drop"
        );

        let codex = build_cli_invocation(
            NativeProfile::Codex,
            Path::new("/usr/local/bin/codex"),
            workspace.path(),
            "gpt-5.4",
            None,
            &bundle,
            &rubric,
            &[],
            None,
        )
        .unwrap();
        let codex_brain_dir = codex
            .brain_dir
            .clone()
            .expect("large bundle must materialize temp brain dir for Codex");
        assert!(codex_brain_dir.join("reference/large-2.md").exists());
        assert!(codex.prompt.contains("concepts/verification.md"));
        assert!(codex.prompt.contains("practices/tdd.md"));
        assert!(codex
            .prompt
            .contains(&codex_brain_dir.display().to_string()));
        assert!(
            codex.prompt.len() < 185 * 1024,
            "Codex prompt must stay bounded near the 150 KiB page budget, got {} bytes",
            codex.prompt.len()
        );
        drop(codex);
        assert!(!codex_brain_dir.exists());
    }

    #[tokio::test]
    async fn rejects_ollama_and_unknown_providers_as_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let runtime_root = dir.path().join("runtime");

        for provider in ["ollama", "custom-adapter"] {
            setup_runtime_with_bundle(&runtime_root, provider, "llama3.2", false, "brain-5", 1);
            let state = test_state(&workspace);
            let status = state.brain_analysis.status(&state, &runtime_root);
            assert!(!status.configured);
            assert!(status
                .unavailable_reason
                .as_deref()
                .unwrap_or("")
                .contains("Codex or Claude Code"));

            let admission = state
                .brain_analysis
                .trigger_manual(state.clone(), runtime_root.clone());
            assert_eq!(admission.outcome, "unavailable");
            assert!(admission
                .reason
                .as_deref()
                .unwrap_or("")
                .contains("Codex or Claude Code"));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn end_to_end_fake_codex_cli_scores_and_publishes_brain_v2_recommendations() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let mut maturities = [Some(3); 14];
        maturities[12] = None;
        maturities[13] = None;
        maturities[0] = Some(2);
        // 12 rated: (11*3 + 2) = 35 -> round(3500/48) = 73
        let output_json = valid_analysis_json(&maturities, "Add deterministic verify script");
        let payload_file = dir.path().join("codex-output.json");
        fs::write(&payload_file, &output_json).unwrap();
        let prompt_capture = dir.path().join("captured-prompt.txt");

        let stub = dir.path().join("fake-codex");
        let script = format!(
            "#!/bin/sh\n\
             set -eu\n\
             cat > '{}'\n\
             python3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"thread.started\"}})); print(json.dumps({{\"type\":\"turn.started\"}})); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"command_execution\",\"command\":\"ls\"}}}})); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            prompt_capture.display(),
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);
        let preview_generation = state.brain_analysis.runs.lock().unwrap().preview_generation;

        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");
        let run_id = admission.run_id.expect("started run must return run_id");

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        let run = status.run.expect("run record present");
        assert_eq!(run.id, run_id);
        assert_eq!(run.state, BrainAnalysisRunState::Succeeded);
        assert!(
            state.brain_analysis.runs.lock().unwrap().preview_generation > preview_generation,
            "a completed attempt must revoke a captured preview generation even after drain"
        );
        let snap = status.latest_snapshot.expect("snapshot saved");
        assert_eq!(snap.coverage, 12);
        assert_eq!(snap.overall_score, Some(73));
        assert_eq!(snap.git_head.as_deref(), Some(head.as_str()));
        assert_eq!(snap.bundle_version, "brain-5");
        assert_eq!(snap.recommendation_ids.len(), 1);

        let recs = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        assert_eq!(recs.len(), 1);
        assert!(recs[0].dedupe_key.starts_with("brain:v2:verification:"));
        assert!(recs[0].assessment.is_none());
        assert_eq!(
            recs[0]
                .brain_analysis
                .as_ref()
                .map(|m| m.snapshot_id.as_str()),
            Some(snap.id.as_str())
        );

        let captured_prompt = fs::read_to_string(&prompt_capture).unwrap();
        assert!(captured_prompt.contains("brain-agent-readiness"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn end_to_end_fake_claude_cli_handles_structured_output_and_result_fields() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(
            &runtime_root,
            "claude-code",
            "claude-sonnet-4-5",
            false,
            "brain-5",
            1,
        );

        let output_json = valid_analysis_json(&[Some(4); 14], "Document release workflow");
        let payload_file = dir.path().join("claude-output.json");
        fs::write(&payload_file, &output_json).unwrap();

        for mode in ["structured_output", "result"] {
            let stub = dir.path().join(format!("fake-claude-{mode}"));
            let script = if mode == "structured_output" {
                format!(
                    "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; obj = json.load(open(sys.argv[1])); print(json.dumps({{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":False,\"result\":\"\",\"structured_output\":obj}}))' '{}'\n",
                    payload_file.display()
                )
            } else {
                format!(
                    "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":False,\"result\":text}}))' '{}'\n",
                    payload_file.display()
                )
            };
            crate::test_support::write_test_executable(&stub, &script);

            let state = test_state(&workspace);
            state
                .brain_analysis
                .set_test_executable("claude-code", stub);
            let admission = state
                .brain_analysis
                .trigger_manual(state.clone(), runtime_root.clone());
            assert_eq!(admission.outcome, "started", "mode={mode}");

            let status =
                wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
            assert_eq!(
                status.run.as_ref().unwrap().state,
                BrainAnalysisRunState::Succeeded,
                "mode={mode}: {:?}",
                status.run
            );
            assert_eq!(status.latest_snapshot.unwrap().overall_score, Some(100));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mid_run_file_edit_git_commit_and_new_observation_do_not_abort_completion() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let initial_head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let started_marker = dir.path().join("started");
        let release_marker = dir.path().join("release");
        let output_json = valid_analysis_json(&[Some(3); 14], "Improve test feedback loop");
        let payload_file = dir.path().join("payload.json");
        fs::write(&payload_file, &output_json).unwrap();

        let stub = dir.path().join("wait-codex");
        let script = format!(
            "#!/bin/sh\n\
             set -eu\n\
             cat > /dev/null\n\
             touch '{}'\n\
             while [ ! -f '{}' ]; do sleep 0.02; done\n\
             python3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            started_marker.display(),
            release_marker.display(),
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);
        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");

        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while !started_marker.exists() && Instant::now() < wait_deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(started_marker.exists(), "stub CLI should have started");

        // Mutate workspace file, advance git HEAD, and record a new Peon observation mid-run.
        let new_head = commit_file(
            &workspace,
            "README.md",
            "# Mid-run edit\n",
            "mid-run commit",
        );
        assert_ne!(new_head, initial_head);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .record_observation(
                "session-midrun",
                ObservationOrigin::Peon,
                "midrun-key-1",
                ObservationCandidate {
                    kind: ObservationKind::VerificationGap,
                    description: "Mid-run observation".into(),
                    evidence: "Cargo check took too long".into(),
                    problem_area: Some("verification".into()),
                    reported_impact: Impact::Medium,
                    confidence: Some(0.9),
                },
            )
            .unwrap();

        fs::write(&release_marker, "go").unwrap();

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            status.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        let snap = status.latest_snapshot.expect("snapshot must persist");
        assert_eq!(snap.overall_score, Some(75));
        assert_eq!(snap.git_head.as_deref(), Some(initial_head.as_str()));
        assert_eq!(snap.recommendation_ids.len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_kills_running_child_marks_cancelled_and_preserves_saved_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let state = test_state(&workspace);
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let prior_snapshot = BrainAnalysisSnapshot {
            id: "prior-snap-1".into(),
            started_at: "2026-12-06T01:00:00Z".into(),
            completed_at: "2026-12-06T01:00:10Z".into(),
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            git_head: Some("abc123".into()),
            bundle_version: "brain-5".into(),
            summary: "Prior saved score.".into(),
            concepts: CONCEPT_IDS
                .iter()
                .map(|id| ConceptRating {
                    concept_id: (*id).into(),
                    maturity: Some(2),
                    rationale: "Prior".into(),
                    next_step: None,
                    evidence_paths: vec!["AGENTS.md".into()],
                })
                .collect(),
            coverage: 14,
            overall_score: Some(50),
            recommendation_ids: vec![],
        };
        BrainAnalysisStore::open(&metadata_root)
            .append_snapshot(prior_snapshot.clone())
            .unwrap();

        let pid_file = dir.path().join("child.pid");
        let stub = dir.path().join("slow-codex");
        let script = format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
            pid_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);
        state.brain_analysis.set_test_executable("codex", stub);

        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");
        let run_id = admission.run_id.unwrap();

        let wait_deadline = Instant::now() + Duration::from_secs(5);
        let pid: libc::pid_t = loop {
            if let Ok(text) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.trim().parse::<libc::pid_t>() {
                    break pid;
                }
            }
            assert!(Instant::now() < wait_deadline, "child pid never recorded");
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        let cancel_started = Instant::now();
        let cancel_resp = state.brain_analysis.cancel(&state, &workspace);
        assert!(cancel_resp.cancelled);
        assert_eq!(cancel_resp.run_id.as_deref(), Some(run_id.as_str()));

        // Child process should be dead promptly.
        let kill_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < kill_deadline {
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            unsafe { libc::kill(pid, 0) } != 0,
            "cancelled child pid {pid} should be terminated promptly"
        );
        assert!(cancel_started.elapsed() < Duration::from_secs(3));

        let status = state.brain_analysis.status(&state, &runtime_root);
        assert_eq!(
            status.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Cancelled
        );
        assert_eq!(status.latest_snapshot, Some(prior_snapshot));
        assert_eq!(status.snapshots.len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_terminates_stalled_cli_marks_failed_and_preserves_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let stub = dir.path().join("hang-codex");
        crate::test_support::write_test_executable(&stub, "#!/bin/sh\nexec sleep 60\n");

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);
        state
            .brain_analysis
            .set_test_timeout(Some(Duration::from_millis(250)));

        let started = Instant::now();
        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(5)).await;
        assert!(started.elapsed() < Duration::from_secs(4));
        let run = status.run.unwrap();
        assert_eq!(run.state, BrainAnalysisRunState::Failed);
        assert!(run
            .error
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("timed out"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn background_guardrails_enforce_opt_in_cooldown_daily_cap_and_unchanged_head_while_manual_bypasses(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");

        let output_json = valid_analysis_json(&[Some(3); 14], "Guardrail test recommendation");
        let payload_file = dir.path().join("bg-payload.json");
        fs::write(&payload_file, &output_json).unwrap();
        let stub = dir.path().join("bg-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        // 1. Default-off (backgroundBrainAnalysis == false, even with legacy enabled == true)
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);
        let state = test_state(&workspace);
        state
            .brain_analysis
            .set_test_executable("codex", stub.clone());
        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(state
            .brain_analysis
            .status(&state, &runtime_root)
            .run
            .is_none());

        // 2. Enable backgroundBrainAnalysis -> first run succeeds and consumes 1 daily background slot
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-5", 1);
        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        let first = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            first.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert!(!first.run.as_ref().unwrap().is_manual);
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        assert_eq!(
            BackgroundUsageStore::open(&runtime_root)
                .count_for_day(&today)
                .unwrap(),
            1
        );

        // 3. Within 60-minute cooldown -> skipped even if git HEAD changes
        commit_file(&workspace, "change1.txt", "v1\n", "commit 1");
        let prev_run_id = first.run.as_ref().unwrap().id.clone();
        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            state
                .brain_analysis
                .status(&state, &runtime_root)
                .run
                .unwrap()
                .id,
            prev_run_id
        );

        // 4. Backdate last run + snapshots > 60 minutes ago, with unchanged git HEAD + bundleVersion -> skipped
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let store = BrainAnalysisStore::open(&metadata_root);
        let backdate_store = |minutes_ago: i64, pin_head: Option<String>| {
            let old_ts = (chrono::Utc::now() - chrono::Duration::minutes(minutes_ago))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let mut file = store.load().unwrap();
            if let Some(run) = file.current_run.as_mut() {
                run.started_at = old_ts.clone();
                run.completed_at = Some(old_ts.clone());
            }
            for snap in &mut file.snapshots {
                snap.started_at = old_ts.clone();
                snap.completed_at = old_ts.clone();
            }
            if let (Some(head), Some(last)) = (pin_head, file.snapshots.last_mut()) {
                last.git_head = Some(head);
            }
            fs::write(store.path(), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
            file.current_run.unwrap()
        };

        let current_head = git2::Repository::open(&workspace)
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();
        let backdated_run = backdate_store(65, Some(current_head.clone()));
        let unchanged_err = check_background_guardrails(
            &store.load().unwrap(),
            &runtime_root,
            &today,
            Some(current_head.as_str()),
            "brain-5",
        )
        .unwrap_err();
        assert!(
            unchanged_err.contains("unchanged"),
            "expected unchanged-head rejection, got: {unchanged_err}"
        );

        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            state
                .brain_analysis
                .status(&state, &runtime_root)
                .run
                .unwrap()
                .id,
            backdated_run.id,
            "unchanged gitHead + bundleVersion must skip background run"
        );

        // 5. Commit again (git HEAD changed + cooldown elapsed) -> background run fires!
        commit_file(&workspace, "change2.txt", "v2\n", "commit 2");
        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        let second = loop {
            let status = state.brain_analysis.status(&state, &runtime_root);
            if status.run.as_ref().is_some_and(|r| {
                r.id != backdated_run.id && r.state != BrainAnalysisRunState::Running
            }) {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "expected second background run to complete"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(
            second.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            BackgroundUsageStore::open(&runtime_root)
                .count_for_day(&today)
                .unwrap(),
            2
        );

        // 5b. Unchanged git HEAD + cooldown elapsed + upgraded bundleVersion -> background run fires!
        let pre_upgrade_run = backdate_store(75, None);
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-6", 2);
        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        let third = loop {
            let status = state.brain_analysis.status(&state, &runtime_root);
            if status.run.as_ref().is_some_and(|r| {
                r.id != pre_upgrade_run.id && r.state != BrainAnalysisRunState::Running
            }) {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "expected background run after bundleVersion upgrade"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(
            third.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            third.latest_snapshot.as_ref().unwrap().bundle_version,
            "brain-6"
        );
        assert_eq!(
            BackgroundUsageStore::open(&runtime_root)
                .count_for_day(&today)
                .unwrap(),
            3
        );

        // 6. Exhaust 4/day cap + backdate ALL run/snapshot timestamps > 60m + change HEAD -> blocked by 4/day cap (not cooldown!)
        let usage = BackgroundUsageStore::open(&runtime_root);
        while usage.count_for_day(&today).unwrap() < DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY {
            usage.record_background_run(&today).unwrap();
        }
        let old_run = backdate_store(90, None);
        let new_head = commit_file(&workspace, "change3.txt", "v3\n", "commit 3");
        let cap_err = check_background_guardrails(
            &store.load().unwrap(),
            &runtime_root,
            &today,
            Some(new_head.as_str()),
            "brain-6",
        )
        .unwrap_err();
        assert!(
            cap_err.contains("Daily background Brain analysis limit reached"),
            "expected 4/day cap rejection rather than cooldown, got: {cap_err}"
        );

        state
            .brain_analysis
            .maybe_trigger_background(state.clone(), runtime_root.clone());
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            state
                .brain_analysis
                .status(&state, &runtime_root)
                .run
                .unwrap()
                .id,
            old_run.id,
            "4/day cap must block background run"
        );

        // 7. Manual trigger bypasses toggle=false, cooldown, 4/day cap, AND unchanged HEAD,
        // and does NOT increment daily background usage counter.
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-6", 2);
        let manual = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(manual.outcome, "started");
        let manual_id = manual.run_id.unwrap();
        let manual_done =
            wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(manual_done.run.as_ref().unwrap().id, manual_id);
        assert_eq!(
            manual_done.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert!(manual_done.run.as_ref().unwrap().is_manual);
        assert_eq!(
            usage.count_for_day(&today).unwrap(),
            DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY,
            "manual run must not increment daily background counter"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn duplicate_manual_trigger_returns_already_running_and_stale_running_status_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let started_marker = dir.path().join("started-dup");
        let stub = dir.path().join("slow-dup-codex");
        let script = format!(
            "#!/bin/sh\ntouch '{}'\nexec sleep 60\n",
            started_marker.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);

        let first = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(first.outcome, "started");
        let first_id = first.run_id.unwrap();

        let second = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(second.outcome, "already_running");
        assert_eq!(second.run_id.as_deref(), Some(first_id.as_str()));

        let cancelled = state.brain_analysis.cancel(&state, &workspace);
        assert!(cancelled.cancelled);

        // Simulate a stale `Running` record persisted from a crashed process (no active in-memory run).
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        BrainAnalysisStore::open(&metadata_root)
            .save_run(BrainAnalysisRunRecord {
                id: "stale-crashed-run".into(),
                state: BrainAnalysisRunState::Running,
                is_manual: true,
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                reasoning_effort: Some("medium".into()),
                started_at: "2026-12-06T00:00:00Z".into(),
                completed_at: None,
                error: None,
                blocked_reason: None,
                snapshot_id: None,
                focus_concept_id: None,
                focus_snapshot_id: None,
                outcome_note: None,
                published_recommendation_ids: Vec::new(),
            })
            .unwrap();

        let status = state.brain_analysis.status(&state, &runtime_root);
        let run = status.run.unwrap();
        assert_eq!(run.id, "stale-crashed-run");
        assert_eq!(run.state, BrainAnalysisRunState::Failed);
        assert!(run.error.as_deref().unwrap_or("").contains("interrupted"));
    }

    #[test]
    fn cli_output_extractors_handle_fences_and_reject_errors() {
        let fenced = "```json\n{\"summary\":\"ok\"}\n```";
        let codex_jsonl = format!(
            "{}\n{}\n",
            serde_json::json!({"type":"item.completed","item":{"type":"agent_message","text":fenced}}),
            serde_json::json!({"type":"turn.completed"})
        );
        assert_eq!(
            extract_codex_output(&codex_jsonl).unwrap(),
            "{\"summary\":\"ok\"}"
        );
        assert!(
            extract_codex_output(&serde_json::json!({"type":"turn.failed"}).to_string()).is_err()
        );
        let msg_then_fail = format!(
            "{}\n{}\n",
            serde_json::json!({"type":"item.completed","item":{"type":"agent_message","text":"{\"summary\":\"partial\"}"}}),
            serde_json::json!({"type":"turn.failed","error":{"message":"aborted"}})
        );
        assert!(
            extract_codex_output(&msg_then_fail).is_err(),
            "turn.failed must take precedence over an earlier agent_message"
        );

        let claude_err = serde_json::json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "result": "boom"
        })
        .to_string();
        assert!(extract_claude_output(&claude_err).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    async fn witness_blocking_worker_custody(worker_retains_custody: bool) {
        const FIXTURE_WAIT: Duration = Duration::from_secs(15);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo");
        fs::create_dir(&path).unwrap();
        let state = test_state(&path);
        let (root, instance_id, worker_lease) = {
            let mut workspace = state.workspace.lock().unwrap();
            let selected = workspace.as_mut().unwrap();
            let root = selected.metadata.root_path();
            let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
            let worker_lease = worker_retains_custody.then(|| lease.clone());
            selected.lease = Some(lease);
            (
                root,
                selected.workflow_observations.instance_id(),
                worker_lease,
            )
        };
        let manager = &state.brain_analysis;
        let generation = manager.retention_preview_generation(&path, &root).unwrap();
        let assert_lease_held = || {
            let Err(error) = WorkspaceLease::acquire(&root) else {
                panic!("a competing handle acquired the workspace lease");
            };
            assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        };
        assert_lease_held();

        let active = Arc::new(ActiveRun::new(
            BrainAnalysisRunRecord {
                id: "brain-run-settlement-fixture".into(),
                state: BrainAnalysisRunState::Running,
                is_manual: true,
                provider: "codex".into(),
                model: "synthetic".into(),
                reasoning_effort: None,
                started_at: now_iso(),
                completed_at: None,
                error: None,
                blocked_reason: None,
                snapshot_id: None,
                focus_concept_id: None,
                focus_snapshot_id: None,
                outcome_note: None,
                published_recommendation_ids: Vec::new(),
            },
            path.clone(),
            instance_id,
            root.clone(),
            None,
        ));
        let key = workspace_key(&path);
        {
            let mut registry = manager.runs.lock().unwrap();
            registry.active.insert(key.clone(), active.clone());
            registry.in_flight.push(active.clone());
        }
        let guard = Arc::new(ActiveRunGuard {
            state: state.clone(),
            workspace_key: key,
            active: active.clone(),
            lease: None,
        });
        let worker_custody = worker_lease.map(|lease| (lease, guard.clone()));

        let (started, worker_started) = tokio::sync::oneshot::channel();
        let (release, worker_release) = std::sync::mpsc::channel();
        let (done, mut worker_done) = tokio::sync::oneshot::channel();
        let outer = tokio::spawn(async move {
            let _guard = guard;
            tokio::task::spawn_blocking(move || {
                let _ = started.send(());
                // A dropped sender also frees the worker if an assertion fails.
                let _ = worker_release.recv();
                if let Some((lease, guard)) = worker_custody {
                    drop(lease);
                    drop(guard);
                }
                let _ = done.send(());
            })
            .await
            .unwrap();
        });
        tokio::time::timeout(FIXTURE_WAIT, worker_started)
            .await
            .expect("blocking worker did not start")
            .unwrap();
        assert_eq!(manager.retention_preview_generation(&path, &root), None);
        outer.abort();
        assert!(outer.await.unwrap_err().is_cancelled());

        // Mirror shutdown's take, cancel-and-drain, drop order on the fixture.
        let retiring_state = state.clone();
        let retirement = tokio::task::spawn_blocking(move || {
            let retired = retiring_state.workspace.lock().unwrap().take().unwrap();
            retiring_state
                .brain_analysis
                .cancel_and_drain(&retired.path, retired.workflow_observations.instance_id());
            drop(retired);
        });
        tokio::time::timeout(FIXTURE_WAIT, retirement)
            .await
            .expect("workspace retirement did not return")
            .unwrap();
        assert!(state.workspace.lock().unwrap().is_none());
        assert_eq!(
            worker_done.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        );

        let finished = || *active.finished.0.lock().unwrap();
        if worker_retains_custody {
            assert!(active.is_cancelled());
            assert!(!finished());
            assert_eq!(manager.retention_preview_generation(&path, &root), None);
            assert_lease_held();
        } else {
            assert!(!active.is_cancelled());
            assert!(finished());
            assert_eq!(
                manager.retention_preview_generation(&path, &root),
                Some(generation)
            );
            drop(WorkspaceLease::acquire(&root).expect("retirement released the lease early"));
        }
        release.send(()).unwrap();
        tokio::time::timeout(FIXTURE_WAIT, worker_done)
            .await
            .expect("blocking worker did not settle")
            .unwrap();
        assert!(finished());
        assert_eq!(
            manager.retention_preview_generation(&path, &root),
            Some(generation)
        );
        drop(WorkspaceLease::acquire(&root).expect("worker settled and released the lease"));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn retention_worker_settlement_outer_guard_releases_before_blocking_worker() {
        witness_blocking_worker_custody(false).await;
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "current_thread")]
    async fn retention_worker_settlement_worker_owned_guard_and_lease_hold_until_release() {
        witness_blocking_worker_custody(true).await;
    }

    #[tokio::test]
    async fn sticky_cancel_watch_and_terminal_lock_prevent_lost_wakeups_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let state = test_state(&workspace);
        let (metadata_root, instance_id) = {
            let guard = state.workspace.lock().unwrap();
            let ws = guard.as_ref().unwrap();
            (
                ws.metadata.root_path(),
                ws.workflow_observations.instance_id(),
            )
        };

        let run = BrainAnalysisRunRecord {
            id: "brain-run-race-test".into(),
            state: BrainAnalysisRunState::Running,
            is_manual: true,
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: None,
            started_at: now_iso(),
            completed_at: None,
            error: None,
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: None,
            focus_snapshot_id: None,
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        };
        let active = Arc::new(ActiveRun::new(
            run.clone(),
            workspace.clone(),
            instance_id,
            metadata_root.clone(),
            None,
        ));
        let manager = BrainAnalysisManager::new();
        BrainAnalysisStore::open(&metadata_root)
            .save_run(run)
            .unwrap();
        {
            let mut registry = manager.runs.lock().unwrap();
            registry
                .active
                .insert(workspace_key(&workspace), active.clone());
            registry.in_flight.push(active.clone());
        }

        // Cancel BEFORE execute_cli_invocation subscribes / polls the watch channel.
        let resp = manager.cancel(&state, &workspace);
        assert!(resp.cancelled);
        assert_eq!(resp.run_id.as_deref(), Some("brain-run-race-test"));

        // Subscribing after cancel() must still resolve immediately (no lost wakeup).
        let mut rx = active.subscribe_cancel();
        let resolved = tokio::time::timeout(
            Duration::from_millis(100),
            rx.wait_for(|&cancelled| cancelled),
        )
        .await;
        assert!(
            resolved.is_ok(),
            "sticky watch channel must not lose cancel wakeup"
        );

        // Late failure persistence after cancel must not overwrite Cancelled on disk.
        persist_failed_run(&state, &active, "late failure".into());
        let stored = BrainAnalysisStore::open(&metadata_root).load().unwrap();
        assert_eq!(
            stored.current_run.unwrap().state,
            BrainAnalysisRunState::Cancelled
        );
    }

    #[tokio::test]
    async fn stale_workspace_instance_skips_late_failed_and_cancelled_disk_writes() {
        let dir = tempfile::tempdir().unwrap();
        let workspace_a = dir.path().join("repo-a");
        let workspace_b = dir.path().join("repo-b");
        fs::create_dir_all(&workspace_a).unwrap();
        fs::create_dir_all(&workspace_b).unwrap();

        let state = test_state(&workspace_a);
        let (metadata_root_a, instance_a) = {
            let guard = state.workspace.lock().unwrap();
            let ws = guard.as_ref().unwrap();
            (
                ws.metadata.root_path(),
                ws.workflow_observations.instance_id(),
            )
        };

        let run = BrainAnalysisRunRecord {
            id: "brain-run-stale-instance".into(),
            state: BrainAnalysisRunState::Running,
            is_manual: true,
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: None,
            started_at: now_iso(),
            completed_at: None,
            error: None,
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: None,
            focus_snapshot_id: None,
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        };
        BrainAnalysisStore::open(&metadata_root_a)
            .save_run(run.clone())
            .unwrap();

        // Retire workspace A by replacing state.workspace with workspace B.
        let replacement = test_state(&workspace_b);
        *state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();

        // 1. Late persist_failed_run for retired workspace A must skip writing to A.
        let active_fail = Arc::new(ActiveRun::new(
            run.clone(),
            workspace_a.clone(),
            instance_a,
            metadata_root_a.clone(),
            None,
        ));
        persist_failed_run(&state, &active_fail, "late error after switch".into());
        let after_fail = BrainAnalysisStore::open(&metadata_root_a).load().unwrap();
        assert_eq!(
            after_fail.current_run.as_ref().unwrap().state,
            BrainAnalysisRunState::Running,
            "persist_failed_run must not write to a retired workspace"
        );

        // 2. Late cancel() for retired workspace A must skip writing Cancelled to A.
        let active_cancel = Arc::new(ActiveRun::new(
            run,
            workspace_a.clone(),
            instance_a,
            metadata_root_a.clone(),
            None,
        ));
        {
            let mut registry = state.brain_analysis.runs.lock().unwrap();
            registry
                .active
                .insert(workspace_key(&workspace_a), active_cancel.clone());
            registry.in_flight.push(active_cancel);
        }
        let resp = state.brain_analysis.cancel(&state, &workspace_a);
        assert!(resp.cancelled);
        let after_cancel = BrainAnalysisStore::open(&metadata_root_a).load().unwrap();
        assert_eq!(
            after_cancel.current_run.as_ref().unwrap().state,
            BrainAnalysisRunState::Running,
            "cancel() must not write Cancelled to a retired workspace"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn enabling_background_after_workspace_select_triggers_on_next_head_observation() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");

        let output_json = valid_analysis_json(&[Some(3); 14], "Post-toggle background analysis");
        let payload_file = dir.path().join("post-toggle-payload.json");
        fs::write(&payload_file, &output_json).unwrap();
        let stub = dir.path().join("post-toggle-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        // Open workspace while backgroundBrainAnalysis is disabled (default).
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);
        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);

        state
            .brain_analysis
            .notify_workspace_selected(state.clone(), runtime_root.clone());
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            state
                .brain_analysis
                .status(&state, &runtime_root)
                .run
                .is_none(),
            "disabled workspace selection must not start a background run"
        );

        // User enables backgroundBrainAnalysis later without creating a new commit.
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-5", 1);
        let triggered = state
            .brain_analysis
            .observe_workspace_git_head(state.clone(), runtime_root.clone());
        assert!(
            triggered,
            "next observe_workspace_git_head tick at the same HEAD must trigger after enabling background analysis"
        );

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            status.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            status.latest_snapshot.as_ref().unwrap().git_head.as_deref(),
            Some(head.as_str())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn commit_observed_during_cooldown_is_not_latched_and_triggers_after_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let first_head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");

        let output_json = valid_analysis_json(&[Some(3); 14], "Post-cooldown background analysis");
        let payload_file = dir.path().join("post-cooldown-payload.json");
        fs::write(&payload_file, &output_json).unwrap();
        let stub = dir.path().join("post-cooldown-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-5", 1);
        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);

        // Initial workspace selection runs and completes for first_head.
        state
            .brain_analysis
            .notify_workspace_selected(state.clone(), runtime_root.clone());
        let first = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            first.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            first.latest_snapshot.as_ref().unwrap().git_head.as_deref(),
            Some(first_head.as_str())
        );
        let first_run_id = first.run.as_ref().unwrap().id.clone();

        // Commit a second HEAD during the 60-minute cooldown and observe it.
        let second_head = commit_file(&workspace, "second.txt", "second\n", "second commit");
        assert_ne!(second_head, first_head);
        let triggered_during_cooldown = state
            .brain_analysis
            .observe_workspace_git_head(state.clone(), runtime_root.clone());
        assert!(
            !triggered_during_cooldown,
            "second commit observed during cooldown must not start a run yet"
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            state
                .brain_analysis
                .status(&state, &runtime_root)
                .run
                .unwrap()
                .id,
            first_run_id
        );

        // Expire the 60-minute cooldown without advancing HEAD again.
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let store = BrainAnalysisStore::open(&metadata_root);
        let old_ts = (chrono::Utc::now() - chrono::Duration::minutes(65))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut file = store.load().unwrap();
        if let Some(run) = file.current_run.as_mut() {
            run.started_at = old_ts.clone();
            run.completed_at = Some(old_ts.clone());
        }
        for snap in &mut file.snapshots {
            snap.started_at = old_ts.clone();
            snap.completed_at = old_ts.clone();
        }
        fs::write(store.path(), serde_json::to_vec_pretty(&file).unwrap()).unwrap();

        // Next observation at the SAME second_head must now trigger because cooldown did not latch it.
        let triggered_after_cooldown = state
            .brain_analysis
            .observe_workspace_git_head(state.clone(), runtime_root.clone());
        assert!(
            triggered_after_cooldown,
            "second commit must trigger once cooldown expires without requiring another commit"
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let second =
            loop {
                let status = state.brain_analysis.status(&state, &runtime_root);
                if status.run.as_ref().is_some_and(|r| {
                    r.id != first_run_id && r.state != BrainAnalysisRunState::Running
                }) {
                    break status;
                }
                assert!(
                    Instant::now() < deadline,
                    "expected post-cooldown background run to complete"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
        assert_eq!(
            second.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            second.latest_snapshot.as_ref().unwrap().git_head.as_deref(),
            Some(second_head.as_str())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bundle_upgrade_at_same_head_triggers_on_observe_workspace_git_head() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");

        let output_json = valid_analysis_json(&[Some(3); 14], "Bundle upgrade background analysis");
        let payload_file = dir.path().join("bundle-upgrade-payload.json");
        fs::write(&payload_file, &output_json).unwrap();
        let stub = dir.path().join("bundle-upgrade-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);

        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-4", 1);
        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);

        // Initial workspace selection runs and latches (head, brain-4).
        state
            .brain_analysis
            .notify_workspace_selected(state.clone(), runtime_root.clone());
        let first = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        assert_eq!(
            first.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            first.latest_snapshot.as_ref().unwrap().bundle_version,
            "brain-4"
        );
        let first_run_id = first.run.as_ref().unwrap().id.clone();

        // Expire the 60-minute cooldown without making any new Git commit.
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let store = BrainAnalysisStore::open(&metadata_root);
        let old_ts = (chrono::Utc::now() - chrono::Duration::minutes(65))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut file = store.load().unwrap();
        if let Some(run) = file.current_run.as_mut() {
            run.started_at = old_ts.clone();
            run.completed_at = Some(old_ts.clone());
        }
        for snap in &mut file.snapshots {
            snap.started_at = old_ts.clone();
            snap.completed_at = old_ts.clone();
        }
        fs::write(store.path(), serde_json::to_vec_pretty(&file).unwrap()).unwrap();

        // Same HEAD + same bundle must stay latched and NOT re-trigger.
        assert!(
            !state
                .brain_analysis
                .observe_workspace_git_head(state.clone(), runtime_root.clone()),
            "unchanged HEAD and unchanged bundle version must not re-trigger"
        );

        // Activate newer signed bundle (brain-5) at the SAME HEAD.
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", true, "brain-5", 2);
        let triggered = state
            .brain_analysis
            .observe_workspace_git_head(state.clone(), runtime_root.clone());
        assert!(
            triggered,
            "activating a newer Brain bundle version at the same HEAD must trigger observe_workspace_git_head"
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let second =
            loop {
                let status = state.brain_analysis.status(&state, &runtime_root);
                if status.run.as_ref().is_some_and(|r| {
                    r.id != first_run_id && r.state != BrainAnalysisRunState::Running
                }) {
                    break status;
                }
                assert!(
                    Instant::now() < deadline,
                    "expected post-bundle-upgrade background run to complete"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
        assert_eq!(
            second.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(
            second.latest_snapshot.as_ref().unwrap().git_head.as_deref(),
            Some(head.as_str())
        );
        assert_eq!(
            second.latest_snapshot.as_ref().unwrap().bundle_version,
            "brain-5"
        );
    }

    async fn isolated_fixture_home(test: &str) -> Option<std::path::PathBuf> {
        crate::test_support::isolated_git_fixture::home(
            &format!("taskmaster::brain_analysis::tests::{test}"),
            "orkworks-brain-analysis-fixture-",
            "brain_analysis.rs",
        )
        .await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn switching_workspace_cancels_in_flight_brain_analysis_and_prevents_late_writes_to_retired_workspace(
    ) {
        let Some(home) = isolated_fixture_home(
    "switching_workspace_cancels_in_flight_brain_analysis_and_prevents_late_writes_to_retired_workspace",
)
.await
else {
    return;
};
        let dir = tempfile::tempdir().unwrap();
        let workspace_a = dir.path().join("repo-a");
        let workspace_b = dir.path().join("repo-b");
        fs::create_dir_all(&workspace_a).unwrap();
        fs::create_dir_all(&workspace_b).unwrap();
        let workspace_a = fs::canonicalize(&workspace_a).unwrap();
        let workspace_b = fs::canonicalize(&workspace_b).unwrap();
        init_git_repo(&workspace_a);
        init_git_repo(&workspace_b);

        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let output_json = valid_analysis_json(
            &[Some(3); 14],
            "Late recommendation must never write to retired workspace A",
        );
        let payload_file = dir.path().join("switch-payload.json");
        fs::write(&payload_file, &output_json).unwrap();
        let pid_file = dir.path().join("switch-child.pid");
        let started_marker = dir.path().join("switch-started");
        let release_gate = dir.path().join("switch-release");
        let stub = dir.path().join("gated-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\necho $$ > '{}'\ntouch '{}'\ncat > /dev/null\nwhile [ ! -f '{}' ]; do sleep 0.02; done\npython3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            pid_file.display(),
            started_marker.display(),
            release_gate.display(),
            payload_file.display(),
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = crate::test_support::test_app_state_with_workspace(&workspace_a);
        *state.workspace.lock().unwrap() = None;
        state
            .brain_analysis
            .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.into()));
        state.brain_analysis.set_test_executable("codex", stub);

        // Open workspace A through SessionApplication so it acquires a real WorkspaceLease.
        let open_a_state = state.clone();
        let open_a_path = workspace_a.clone();
        let fixture_storage = home.join(".orkworks/workspaces");
        let open_a_storage = fixture_storage.clone();
        tokio::task::spawn_blocking(move || {
            crate::session_application::SessionApplication::new(open_a_state)
                .open_workspace(open_a_path, &open_a_storage)
        })
        .await
        .unwrap()
        .unwrap();

        let global_dir_a = crate::workspace_runtime::fixture_workspace_metadata_dir(
            &fixture_storage,
            &workspace_a,
        );

        // Start a Brain analysis run on workspace A.
        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");

        let wait_deadline = Instant::now() + Duration::from_secs(5);
        let child_pid: libc::pid_t = loop {
            if started_marker.exists() {
                if let Ok(text) = fs::read_to_string(&pid_file) {
                    if let Ok(pid) = text.trim().parse::<libc::pid_t>() {
                        break pid;
                    }
                }
            }
            assert!(Instant::now() < wait_deadline, "stub CLI never started");
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        // Switch away to workspace B while workspace A's Brain analysis is still running.
        let switch_state = state.clone();
        let switch_path = workspace_b.clone();
        tokio::task::spawn_blocking(move || {
            crate::session_application::SessionApplication::new(switch_state)
                .open_workspace(switch_path, &fixture_storage)
        })
        .await
        .unwrap()
        .unwrap();

        // Workspace A's lease must now be released, and its Brain analysis child process
        // must ALREADY be terminated and drained before the lease was dropped.
        let _reacquired_lease_a = crate::workspace_runtime::WorkspaceLease::acquire(&global_dir_a)
            .expect("workspace A lease must be released after switching to workspace B");

        assert!(
            unsafe { libc::kill(child_pid, 0) } != 0,
            "switching away from workspace A must cancel and drain its in-flight Brain analysis child (pid {child_pid}) before releasing its lease"
        );

        // Even if the gate file appears later, zero late snapshot or recommendation writes
        // may land in retired workspace A.
        fs::write(&release_gate, "go\n").unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;

        let stored_a = BrainAnalysisStore::open(&global_dir_a).load().unwrap();
        assert!(
            stored_a.snapshots.is_empty(),
            "retired workspace A must receive zero late Brain analysis snapshots after switch, found {}",
            stored_a.snapshots.len()
        );
        let recs_a = crate::taskmaster::store::RecommendationStore::open(global_dir_a.clone())
            .unwrap()
            .list()
            .unwrap();
        assert!(
            recs_a.is_empty(),
            "retired workspace A must receive zero late Brain recommendations after switch, found {}",
            recs_a.len()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn descendant_holding_stdout_open_times_out_and_is_terminated() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let descendant_pid_tmp = dir.path().join("descendant.pid.tmp");
        let descendant_pid_file = dir.path().join("descendant.pid");
        let stub = dir.path().join("leaky-descendant-timeout-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\nsleep 30 &\nprintf '%s\\n' \"$!\" > '{}' && mv '{}' '{}'\necho 'partial stdout before exit'\nexit 0\n",
            descendant_pid_tmp.display(),
            descendant_pid_tmp.display(),
            descendant_pid_file.display(),
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);
        state
            .brain_analysis
            .set_test_timeout(Some(Duration::from_millis(350)));

        let started = Instant::now();
        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");

        let wait_deadline = Instant::now() + Duration::from_secs(5);
        let descendant_pid: libc::pid_t = loop {
            if let Ok(text) = fs::read_to_string(&descendant_pid_file) {
                if let Ok(pid) = text.trim().parse::<libc::pid_t>() {
                    break pid;
                }
            }
            assert!(
                Instant::now() < wait_deadline,
                "descendant pid was never recorded"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(5)).await;
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "timeout must bound stdout draining when a descendant holds the pipe open"
        );
        let run = status.run.expect("run record should exist");
        assert_eq!(run.state, BrainAnalysisRunState::Failed);
        assert!(run
            .error
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("timed out"));

        let kill_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < kill_deadline {
            if unsafe { libc::kill(descendant_pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            unsafe { libc::kill(descendant_pid, 0) } != 0,
            "descendant pid {descendant_pid} holding stdout open must be terminated on timeout"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn descendant_holding_stdout_open_cancels_cleanly_and_is_terminated() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let main_pid_tmp = dir.path().join("main.pid.tmp");
        let main_pid_file = dir.path().join("main.pid");
        let descendant_pid_tmp = dir.path().join("descendant.pid.tmp");
        let descendant_pid_file = dir.path().join("descendant.pid");
        let stub = dir.path().join("leaky-descendant-cancel-codex");
        let script = format!(
            "#!/bin/sh\nset -eu\ncat > /dev/null\nprintf '%s\\n' \"$$\" > '{}' && mv '{}' '{}'\nsleep 30 &\nprintf '%s\\n' \"$!\" > '{}' && mv '{}' '{}'\necho 'partial stdout before exit'\nexit 0\n",
            main_pid_tmp.display(),
            main_pid_tmp.display(),
            main_pid_file.display(),
            descendant_pid_tmp.display(),
            descendant_pid_tmp.display(),
            descendant_pid_file.display(),
        );
        crate::test_support::write_test_executable(&stub, &script);

        let state = test_state(&workspace);
        state.brain_analysis.set_test_executable("codex", stub);

        let admission = state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root.clone());
        assert_eq!(admission.outcome, "started");
        let run_id = admission.run_id.unwrap();

        let wait_deadline = Instant::now() + Duration::from_secs(5);
        let (main_pid, descendant_pid): (libc::pid_t, libc::pid_t) = loop {
            if let (Ok(main_text), Ok(desc_text)) = (
                fs::read_to_string(&main_pid_file),
                fs::read_to_string(&descendant_pid_file),
            ) {
                if let (Ok(mpid), Ok(dpid)) = (
                    main_text.trim().parse::<libc::pid_t>(),
                    desc_text.trim().parse::<libc::pid_t>(),
                ) {
                    break (mpid, dpid);
                }
            }
            assert!(
                Instant::now() < wait_deadline,
                "main/descendant pids were never recorded"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        // Wait until the main CLI process has exited and been reaped, leaving only the
        // descendant holding stdout open during the stream-draining phase.
        let exit_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < exit_deadline {
            if unsafe { libc::kill(main_pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(
            unsafe { libc::kill(main_pid, 0) } != 0,
            "main CLI pid {main_pid} should have exited"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;

        let workspace_instance_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .workflow_observations
            .instance_id();

        let cancel_started = Instant::now();
        let cancel_resp = state.brain_analysis.cancel(&state, &workspace);
        assert!(cancel_resp.cancelled);
        assert_eq!(cancel_resp.run_id.as_deref(), Some(run_id.as_str()));

        // cancel_and_drain must also finish promptly instead of leaving an in-flight task behind.
        let drain_state = state.clone();
        let drain_workspace = workspace.clone();
        tokio::task::spawn_blocking(move || {
            drain_state
                .brain_analysis
                .cancel_and_drain(&drain_workspace, workspace_instance_id);
        })
        .await
        .unwrap();
        assert!(
            cancel_started.elapsed() < Duration::from_secs(3),
            "cancelling during descendant stdout drain must settle promptly"
        );

        let kill_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < kill_deadline {
            if unsafe { libc::kill(descendant_pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            unsafe { libc::kill(descendant_pid, 0) } != 0,
            "descendant pid {descendant_pid} holding stdout open must be terminated on cancel"
        );

        let status = state.brain_analysis.status(&state, &runtime_root);
        assert_eq!(
            status.run.as_ref().unwrap().state,
            BrainAnalysisRunState::Cancelled
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_brain_custody_marker_child() {
        if let Some(path) = std::env::var_os("ORKWORKS_BRAIN_CUSTODY_MARKER") {
            fs::write(path, b"fixture ran").unwrap();
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_codex_selection_retains_pin_and_fails_closed_without_loose_fallback() {
        use crate::providers::native_inference::{InstalledCodexSelection, RegisteredCodexBinding};
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("bin");
        fs::create_dir(&parent).unwrap();
        let exe = parent.join("codex.exe");
        fs::write(&exe, b"synthetic registered codex fixture").unwrap();

        let binding = RegisteredCodexBinding::fixture_with_selection(&exe, || true).unwrap();
        let expected_program = binding.program().to_path_buf();
        let probe_called = AtomicBool::new(false);
        let resolved = resolve_windows_codex_selection(
            Ok(InstalledCodexSelection::Registered(binding)),
            || {
                probe_called.store(true, Ordering::SeqCst);
                Some(PathBuf::from(r"C:\unexpected\codex.exe"))
            },
        )
        .unwrap();
        assert!(!probe_called.load(Ordering::SeqCst));
        assert_eq!(resolved.invocation_path(), expected_program.as_path());
        assert!(resolved.registered_codex.is_some());
        // Custody handles must stay pinned while ResolvedCliExecutable is held.
        assert!(fs::write(&exe, b"replaced").is_err());
        assert!(fs::rename(&exe, parent.join("renamed.exe")).is_err());
        assert!(fs::rename(&parent, dir.path().join("renamed-bin")).is_err());
        drop(resolved);
        fs::rename(&parent, dir.path().join("renamed-bin")).unwrap();

        // Inherited selection uses only the inherited probe and fails closed on miss.
        let inherited_exe = dir.path().join("inherited-codex.exe");
        fs::write(&inherited_exe, b"synthetic inherited codex fixture").unwrap();
        let inherited =
            resolve_windows_codex_selection(Ok(InstalledCodexSelection::Inherited), || {
                Some(inherited_exe.clone())
            })
            .unwrap();
        assert_eq!(inherited.invocation_path(), inherited_exe.as_path());
        assert!(inherited.registered_codex.is_none());
        assert!(
            resolve_windows_codex_selection(Ok(InstalledCodexSelection::Inherited), || None,)
                .is_err()
        );
        assert!(
            resolve_windows_codex_selection(Ok(InstalledCodexSelection::Inherited), || Some(
                PathBuf::from(r"relative\codex.exe")
            ),)
            .is_err()
        );

        // Missing, indeterminate, and pin errors must fail closed without probing PATH.
        for outcome in [
            Ok(InstalledCodexSelection::Missing),
            Ok(InstalledCodexSelection::Indeterminate),
            Err(std::io::Error::other("pin failed")),
        ] {
            let called = AtomicBool::new(false);
            let error = resolve_windows_codex_selection(outcome, || {
                called.store(true, Ordering::SeqCst);
                Some(PathBuf::from(r"C:\loose-fallback\codex.exe"))
            })
            .unwrap_err();
            assert!(
                !called.load(Ordering::SeqCst),
                "must not fall back: {error}"
            );
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    async fn windows_registered_codex_execute_verifies_exact_child_and_blocks_stale_resume() {
        use crate::providers::native_inference::RegisteredCodexBinding;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let current_exe = std::env::current_exe().unwrap();
        let make_prepared = |program: &Path, marker: &Path| {
            let mut command = Command::new(program);
            command.args([
                "--exact",
                "taskmaster::brain_analysis::tests::windows_brain_custody_marker_child",
            ]);
            command.env("ORKWORKS_BRAIN_CUSTODY_MARKER", marker);
            PreparedCliInvocation {
                command,
                prompt: String::new(),
                brain_dir: None,
                _temp_files: RunTempFiles {
                    temp_dir: Some(tempfile::tempdir().unwrap()),
                    readonly_files: Vec::new(),
                },
            }
        };
        let make_active = || {
            ActiveRun::new(
                BrainAnalysisRunRecord {
                    id: "brain-run-custody-test".into(),
                    state: BrainAnalysisRunState::Running,
                    is_manual: true,
                    provider: "codex".into(),
                    model: "gpt-5.4".into(),
                    reasoning_effort: None,
                    started_at: now_iso(),
                    completed_at: None,
                    error: None,
                    blocked_reason: None,
                    snapshot_id: None,
                    focus_concept_id: None,
                    focus_snapshot_id: None,
                    outcome_note: None,
                    published_recommendation_ids: Vec::new(),
                },
                dir.path().to_path_buf(),
                1,
                dir.path().to_path_buf(),
                None,
            )
        };

        // Positive: exact current child passes verification and runs.
        let positive_marker = dir.path().join("positive.marker");
        let positive_binding =
            RegisteredCodexBinding::fixture_with_selection(&current_exe, || true).unwrap();
        let positive_exec = ResolvedCliExecutable::from_registered_codex(positive_binding);
        let outcome = execute_cli_invocation(
            make_prepared(&positive_exec.launch_executable(), &positive_marker),
            &positive_exec,
            &make_active(),
            Duration::from_secs(10),
            None,
        )
        .await;
        assert!(
            matches!(
                outcome,
                CliOutcome::Completed {
                    exit_code: Some(0),
                    ..
                }
            ),
            "expected positive registered child to succeed"
        );
        assert!(positive_marker.exists(), "positive child should have run");

        // Negative 1: selection flips stale after spawn, before suspended-child resume.
        let stale_marker = dir.path().join("stale.marker");
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = calls.clone();
        let stale_binding =
            RegisteredCodexBinding::fixture_with_selection(&current_exe, move || {
                calls_ref.fetch_add(1, Ordering::SeqCst) == 0
            })
            .unwrap();
        let stale_exec = ResolvedCliExecutable::from_registered_codex(stale_binding);
        let outcome = execute_cli_invocation(
            make_prepared(&stale_exec.launch_executable(), &stale_marker),
            &stale_exec,
            &make_active(),
            Duration::from_secs(10),
            None,
        )
        .await;
        assert!(
            matches!(outcome, CliOutcome::Failed(ref msg) if msg.contains("verification failed")),
            "expected pre-resume verification failure"
        );
        assert!(
            calls.load(Ordering::SeqCst) >= 2,
            "must check currentness both pre-spawn and pre-resume"
        );
        assert!(
            !stale_marker.exists(),
            "stale suspended child must never execute configured code"
        );

        // Negative 2: bound executable differs from spawned child image.
        let decoy = dir.path().join("decoy.exe");
        fs::write(&decoy, b"different executable identity").unwrap();
        let wrong_marker = dir.path().join("wrong.marker");
        let decoy_binding =
            RegisteredCodexBinding::fixture_with_selection(&decoy, || true).unwrap();
        let decoy_exec = ResolvedCliExecutable::from_registered_codex(decoy_binding);
        let outcome = execute_cli_invocation(
            make_prepared(&current_exe, &wrong_marker),
            &decoy_exec,
            &make_active(),
            Duration::from_secs(10),
            None,
        )
        .await;
        assert!(
            matches!(outcome, CliOutcome::Failed(ref msg) if msg.contains("verification failed")),
            "expected child image mismatch failure"
        );
        assert!(
            !wrong_marker.exists(),
            "mismatched suspended child must never execute configured code"
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_registered_codex_publication_blocks_when_selection_changes_mid_flight() {
        use crate::providers::native_inference::RegisteredCodexBinding;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let workspace_path = dir.path().join("repo");
        fs::create_dir_all(&workspace_path).unwrap();
        let git_head = Some(init_git_repo(&workspace_path));
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let state = test_state(&workspace_path);
        let workspace = capture_workspace(&state).unwrap();
        let runtime = state.brain_analysis.open_runtime(&runtime_root);
        let (bundle, rubric) = load_verified_bundle_and_rubric(&runtime).unwrap();
        let config = ResolvedConfig {
            profile: NativeProfile::Codex,
            model: "gpt-5.4".into(),
            reasoning_effort: None,
        };

        let exe = dir.path().join("codex.exe");
        fs::write(&exe, b"synthetic registered codex fixture").unwrap();
        let current = Arc::new(AtomicBool::new(false));
        let binding = RegisteredCodexBinding::fixture(&exe, current.clone()).unwrap();
        let executable = ResolvedCliExecutable::from_registered_codex(binding);

        let concepts: Vec<Value> = CONCEPT_IDS
            .iter()
            .map(|id| {
                json!({
                    "conceptId": id,
                    "maturity": 2,
                    "rationale": "Verified in fixture.",
                    "nextStep": null,
                    "evidencePaths": ["AGENTS.md"]
                })
            })
            .collect();
        let payload = json!({
            "summary": "Fixture summary",
            "concepts": concepts,
            "recommendations": [{
                "title": "Add fixture check",
                "summary": "Keep fixture checks green.",
                "proposedImprovement": "Run fixture checks in CI.",
                "expectedBenefit": "Catches regressions earlier.",
                "targetSurface": "test",
                "priority": "medium",
                "conceptIds": [CONCEPT_IDS[0]],
                "evidencePaths": ["AGENTS.md"],
                "verificationHint": null
            }]
        });
        let raw_stdout = serde_json::to_string(&json!({
            "type": "item.completed",
            "item": {
                "type": "agent_message",
                "text": serde_json::to_string(&payload).unwrap()
            }
        }))
        .unwrap();

        let active = Arc::new(ActiveRun::new(
            BrainAnalysisRunRecord {
                id: "brain-run-stale-pub".into(),
                state: BrainAnalysisRunState::Running,
                is_manual: true,
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                reasoning_effort: None,
                started_at: now_iso(),
                completed_at: None,
                error: None,
                blocked_reason: None,
                snapshot_id: None,
                focus_concept_id: None,
                focus_snapshot_id: None,
                outcome_note: None,
                published_recommendation_ids: Vec::new(),
            },
            workspace.workspace_path.clone(),
            workspace.workspace_instance_id,
            workspace.metadata_root.clone(),
            workspace.lease.clone(),
        ));

        finalize_completed_brain_analysis(
            &state,
            &active,
            &workspace,
            &config,
            &executable,
            None,
            &bundle,
            &rubric,
            git_head.clone(),
            true,
            None,
            &raw_stdout,
        );

        let stored = BrainAnalysisStore::open(&workspace.metadata_root)
            .load()
            .unwrap();
        let run = stored.current_run.as_ref().unwrap();
        assert_eq!(run.state, BrainAnalysisRunState::Failed);
        assert!(
            run.error
                .as_deref()
                .is_some_and(|msg| msg.contains("selection changed")),
            "expected stale-selection error, got {:?}",
            run.error
        );
        assert!(
            stored.snapshots.is_empty(),
            "stale run must not save snapshot"
        );
        assert!(
            workspace.recommendation_store.list().unwrap().is_empty(),
            "stale run must not publish recommendations"
        );

        // Positive control: when selection remains current, publication succeeds.
        current.store(true, Ordering::SeqCst);
        let active_ok = Arc::new(ActiveRun::new(
            BrainAnalysisRunRecord {
                id: "brain-run-current-pub".into(),
                state: BrainAnalysisRunState::Running,
                is_manual: true,
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                reasoning_effort: None,
                started_at: now_iso(),
                completed_at: None,
                error: None,
                blocked_reason: None,
                snapshot_id: None,
                focus_concept_id: None,
                focus_snapshot_id: None,
                outcome_note: None,
                published_recommendation_ids: Vec::new(),
            },
            workspace.workspace_path.clone(),
            workspace.workspace_instance_id,
            workspace.metadata_root.clone(),
            workspace.lease.clone(),
        ));
        finalize_completed_brain_analysis(
            &state,
            &active_ok,
            &workspace,
            &config,
            &executable,
            None,
            &bundle,
            &rubric,
            git_head,
            true,
            None,
            &raw_stdout,
        );
        let stored_ok = BrainAnalysisStore::open(&workspace.metadata_root)
            .load()
            .unwrap();
        assert_eq!(
            stored_ok.current_run.as_ref().unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
        assert_eq!(stored_ok.snapshots.len(), 1);
        assert_eq!(workspace.recommendation_store.list().unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn focused_codex_run_publishes_recommendation_without_mutating_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let head = init_git_repo(&workspace);
        let runtime_root = dir.path().join("runtime");
        setup_runtime_with_bundle(&runtime_root, "codex", "gpt-5.4", false, "brain-5", 1);

        let state = test_state(&workspace);
        let metadata_root = {
            let guard = state.workspace.lock().unwrap();
            guard.as_ref().unwrap().metadata.root_path()
        };

        // Seed two snapshots (historical + latest) so we verify historical targeting too.
        let store = BrainAnalysisStore::open(&metadata_root);
        let make_concepts =
            |next_step: Option<&str>| -> Vec<crate::taskmaster::brain_analysis_store::ConceptRating> {
                CONCEPT_IDS
                    .iter()
                    .map(|id| crate::taskmaster::brain_analysis_store::ConceptRating {
                    concept_id: (*id).into(),
                    maturity: Some(3),
                    rationale: format!("Checked {id}."),
                    next_step: if *id == "context-discovery" {
                        next_step.map(str::to_string)
                    } else if *id == "progressive-disclosure" {
                        None
                    } else {
                        Some(format!("Improve {id}."))
                    },
                    evidence_paths: vec!["AGENTS.md".into()],
                })
                .collect()
        };
        let older_snap = BrainAnalysisSnapshot {
            id: "brain-snapshot-older".into(),
            started_at: "2026-12-01T08:00:00Z".into(),
            completed_at: "2026-12-01T08:01:00Z".into(),
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            git_head: Some(head.clone()),
            bundle_version: "brain-5".into(),
            summary: "Older baseline.".into(),
            concepts: make_concepts(Some("Link README Compose quick start to CI commands.")),
            coverage: 14,
            overall_score: Some(75),
            recommendation_ids: vec![],
        };
        let latest_snap = BrainAnalysisSnapshot {
            id: "brain-snapshot-latest".into(),
            started_at: "2026-12-06T08:00:00Z".into(),
            completed_at: "2026-12-06T08:01:00Z".into(),
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            git_head: Some(head.clone()),
            bundle_version: "brain-5".into(),
            summary: "Latest baseline.".into(),
            concepts: make_concepts(Some("Document Compose quick start in README.md.")),
            coverage: 14,
            overall_score: Some(95),
            recommendation_ids: vec![],
        };
        for snap in [older_snap.clone(), latest_snap.clone()] {
            store
                .record_completed_run(
                    BrainAnalysisRunRecord {
                        id: format!("run-for-{}", snap.id),
                        state: BrainAnalysisRunState::Succeeded,
                        is_manual: true,
                        provider: "codex".into(),
                        model: "gpt-5.4".into(),
                        reasoning_effort: Some("medium".into()),
                        started_at: snap.started_at.clone(),
                        completed_at: Some(snap.completed_at.clone()),
                        error: None,
                        blocked_reason: None,
                        snapshot_id: Some(snap.id.clone()),
                        focus_concept_id: None,
                        focus_snapshot_id: None,
                        outcome_note: None,
                        published_recommendation_ids: Vec::new(),
                    },
                    snap,
                )
                .unwrap();
        }

        // Validation guards: unknown snapshot and concept without nextStep are rejected.
        let missing_snap = state.brain_analysis.trigger_focused(
            state.clone(),
            runtime_root.clone(),
            "brain-snapshot-missing".into(),
            "context-discovery".into(),
        );
        assert_eq!(missing_snap.outcome, "unavailable");

        let no_next_step = state.brain_analysis.trigger_focused(
            state.clone(),
            runtime_root.clone(),
            "brain-snapshot-latest".into(),
            "progressive-disclosure".into(),
        );
        assert_eq!(no_next_step.outcome, "unavailable");

        let focused_json = json!({
            "summary": "README Compose command still diverges from CI.",
            "recommendation": {
                "title": "Align README Compose quick start with CI",
                "summary": "Link README Compose steps to the CI-verified command.",
                "proposedImprovement": "Update README.md Compose quick start to invoke the maintained CI command.",
                "expectedBenefit": "Agents and contributors run the maintained Compose path immediately.",
                "targetSurface": "documentation",
                "priority": "medium",
                "conceptIds": ["context-discovery"],
                "evidencePaths": ["AGENTS.md"],
                "verificationHint": "Run pnpm --dir docs docs:check"
            }
        })
        .to_string();
        let payload_file = dir.path().join("focused-output.json");
        fs::write(&payload_file, &focused_json).unwrap();
        let prompt_capture = dir.path().join("focused-prompt.txt");
        let stub = dir.path().join("fake-codex-focused");
        let script = format!(
            "#!/bin/sh\n\
             set -eu\n\
             cat > '{}'\n\
             python3 -c 'import json, sys; text = open(sys.argv[1]).read(); print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":text}}}})); print(json.dumps({{\"type\":\"turn.completed\"}}))' '{}'\n",
            prompt_capture.display(),
            payload_file.display()
        );
        crate::test_support::write_test_executable(&stub, &script);
        state.brain_analysis.set_test_executable("codex", stub);

        // Seed an existing proposed Brain recommendation for a different area so we prove
        // focused runs do NOT supersede unrelated proposed cards.
        let existing_proposed_ids = {
            let guard = state.workspace.lock().unwrap();
            let ws = guard.as_ref().unwrap();
            crate::taskmaster::publish_brain_analysis_recommendations(
                &ws.recommendation_store,
                &ws.path.display().to_string(),
                "brain-snapshot-latest",
                Some(head.as_str()),
                true,
                &[
                    crate::taskmaster::brain_analysis_store::ProposedBrainRecommendation {
                        title: "Add verification script".into(),
                        summary: "Add scripts/verify-repo.sh.".into(),
                        proposed_improvement: "Create scripts/verify-repo.sh.".into(),
                        expected_benefit: "Consistent verification.".into(),
                        target_surface: crate::taskmaster::TargetSurface::Test,
                        priority: crate::workflow_observations::Impact::High,
                        concept_ids: vec!["verification".into()],
                        evidence_paths: vec!["AGENTS.md".into()],
                        verification_hint: None,
                    },
                ],
            )
            .unwrap()
        };
        assert_eq!(existing_proposed_ids.len(), 1);

        // Run against the older historical snapshot to prove historical targeting works.
        let admission = state.brain_analysis.trigger_focused(
            state.clone(),
            runtime_root.clone(),
            "brain-snapshot-older".into(),
            "context-discovery".into(),
        );
        assert_eq!(admission.outcome, "started");
        let run_id = admission.run_id.expect("focused run id");

        let status = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        let run = status.run.expect("run record");
        assert_eq!(run.id, run_id);
        assert_eq!(run.state, BrainAnalysisRunState::Succeeded);
        assert_eq!(run.snapshot_id, None);
        assert_eq!(run.focus_concept_id.as_deref(), Some("context-discovery"));
        assert_eq!(
            run.focus_snapshot_id.as_deref(),
            Some("brain-snapshot-older")
        );
        assert_eq!(run.published_recommendation_ids.len(), 1);
        assert_eq!(status.snapshots.len(), 2);
        assert_eq!(
            status.latest_snapshot.as_ref().map(|s| s.id.as_str()),
            Some("brain-snapshot-latest")
        );
        assert_eq!(
            status
                .latest_snapshot
                .as_ref()
                .and_then(|s| s.overall_score),
            Some(95)
        );

        let recs = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap();
        assert_eq!(recs.len(), 2);
        let existing_rec = recs
            .iter()
            .find(|r| r.id == existing_proposed_ids[0])
            .expect("existing recommendation still present");
        assert_eq!(
            existing_rec.status,
            crate::taskmaster::RecommendationStatus::Proposed,
            "focused run must NOT supersede unrelated proposed Brain recommendations"
        );
        let focused_rec = recs
            .iter()
            .find(|r| r.id == run.published_recommendation_ids[0])
            .expect("focused recommendation present");
        assert!(focused_rec
            .dedupe_key
            .starts_with("brain:v2:context-discovery:"));
        assert_eq!(
            focused_rec
                .brain_analysis
                .as_ref()
                .map(|m| m.snapshot_id.as_str()),
            Some("brain-snapshot-older")
        );

        let captured_prompt = fs::read_to_string(&prompt_capture).unwrap();
        assert!(captured_prompt.contains("Link README Compose quick start to CI commands."));
        assert!(captured_prompt.contains("context-discovery"));

        // Second focused run returns recommendation: null (already addressed) and includes existing active rec in prompt.
        let resolved_json = json!({
            "summary": "This finding is already covered by the existing README recommendation.",
            "recommendation": null
        })
        .to_string();
        fs::write(&payload_file, &resolved_json).unwrap();

        let second = state.brain_analysis.trigger_focused(
            state.clone(),
            runtime_root.clone(),
            "brain-snapshot-latest".into(),
            "context-discovery".into(),
        );
        assert_eq!(second.outcome, "started");
        let status2 = wait_for_run_terminal(&state, &runtime_root, Duration::from_secs(10)).await;
        let run2 = status2.run.expect("second run record");
        assert_eq!(run2.state, BrainAnalysisRunState::Succeeded);
        assert!(run2.published_recommendation_ids.is_empty());
        assert_eq!(
            run2.outcome_note.as_deref(),
            Some("This finding is already covered by the existing README recommendation.")
        );
        assert_eq!(status2.snapshots.len(), 2);
        let second_prompt = fs::read_to_string(&prompt_capture).unwrap();
        assert!(second_prompt.contains("Align README Compose quick start with CI"));
    }
}
