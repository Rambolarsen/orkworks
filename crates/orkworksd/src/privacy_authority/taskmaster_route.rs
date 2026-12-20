//! Taskmaster Ollama and Brain analysis CLI workspace/route/context candidate,
//! preference-revocation ordering, reviewed-disclosure challenges, and atomic
//! single-purpose grant approval. Live Brain analysis CLI admission uses this
//! owner via `taskmaster_dispatch`.
use super::{
    ollama_route::QualifiedRoute,
    peon_route::{route_error, AdoptedWorkspace, MAX_PENDING_REVIEWS, REVIEW_CHALLENGE_TTL},
    safe_text, Binding, Context, Error, Execution, Purpose, Revision, Snapshot, WorkspaceScope,
};
use crate::{
    providers::native_inference::NativeProfile,
    taskmaster::{
        brain_analysis::{
            resolve_brain_config, ResolvedCliExecutable, ResolvedConfig,
            BACKGROUND_COOLDOWN_MINUTES, EMBEDDED_BRAIN_PAGE_BUDGET_BYTES,
            MAX_OBSERVATION_DESCRIPTION_CHARS, MAX_OBSERVATION_EVIDENCE_CHARS,
            MAX_PROMPT_OBSERVATIONS,
        },
        brain_analysis_store::DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY,
        context::{
            MAX_ASSESSMENT_WORKFLOW_OBSERVATIONS, MAX_DEPTH, MAX_FILES, MAX_FILE_BYTES, MAX_PATHS,
            MAX_PROPOSED_RECOMMENDATIONS, MAX_RECENT_WORKFLOW_OBSERVATIONS, MAX_TOTAL_BYTES,
        },
        provider_catalog::NativeRevision,
        runtime::{
            effective_settings, ContextLevel, NativePrivacyRouteExpectation, TaskmasterRuntime,
            TaskmasterSelection, TaskmasterSettings,
        },
    },
    AppState,
};
use sha2::{Digest, Sha256};

const MAX_CATALOG_PATHS: usize = 512;
const MAX_CATALOG_BYTES: usize = 16 * 1024;
const IMPROVEMENT_MAX_FILES: usize = 32;
const IMPROVEMENT_MAX_RANGES: usize = 32;
const IMPROVEMENT_MAX_BYTES: usize = 64 * 1024;
const IMPROVEMENT_MAX_RANGE_BYTES: usize = 8 * 1024;
const MAX_ROLLUP_INPUT_BYTES: usize = 128 * 1024;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::{Path, PathBuf},
    time::Instant,
};

/// Single-use, memory-only opaque challenge returned by
/// `POST /settings/privacy/taskmaster-disclosure/review`. Never persisted or reused.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct TaskmasterReviewToken([u8; 32]);

impl PartialEq for TaskmasterReviewToken {
    fn eq(&self, other: &Self) -> bool {
        self.ct_eq(other)
    }
}

impl Eq for TaskmasterReviewToken {}

impl fmt::Debug for TaskmasterReviewToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TaskmasterReviewToken([redacted])")
    }
}

impl TaskmasterReviewToken {
    pub(super) fn generate() -> Result<Self, Error> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
        Ok(Self(bytes))
    }

    fn ct_eq(&self, other: &Self) -> bool {
        let mut diff = 0u8;
        for (a, b) in self.0.iter().zip(other.0.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

pub(super) struct PendingTaskmasterReview {
    expected_revision: Option<Revision>,
    route: PreparedTaskmasterRoute,
    binding: Binding,
}

pub(super) struct PendingTaskmasterEntry<T> {
    token: TaskmasterReviewToken,
    created_at: Instant,
    payload: T,
}

pub(super) struct PendingTaskmasterReviews<T = PendingTaskmasterReview> {
    entries: Vec<PendingTaskmasterEntry<T>>,
}

impl<T> Default for PendingTaskmasterReviews<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<T> PendingTaskmasterReviews<T> {
    pub(super) fn insert(
        &mut self,
        token: TaskmasterReviewToken,
        now: Instant,
        payload: T,
    ) -> Vec<PendingTaskmasterEntry<T>> {
        let mut evicted = Vec::new();
        let mut kept = Vec::with_capacity(MAX_PENDING_REVIEWS);
        for entry in self.entries.drain(..) {
            if now.saturating_duration_since(entry.created_at) > REVIEW_CHALLENGE_TTL {
                evicted.push(entry);
            } else {
                kept.push(entry);
            }
        }
        while kept.len() >= MAX_PENDING_REVIEWS {
            evicted.push(kept.remove(0));
        }
        kept.push(PendingTaskmasterEntry {
            token,
            created_at: now,
            payload,
        });
        self.entries = kept;
        evicted
    }

    pub(super) fn take(
        &mut self,
        token: TaskmasterReviewToken,
        now: Instant,
    ) -> (Option<T>, Vec<PendingTaskmasterEntry<T>>) {
        let mut evicted = Vec::new();
        let mut kept = Vec::with_capacity(self.entries.len());
        let mut matched = None;
        for entry in self.entries.drain(..) {
            let expired = now.saturating_duration_since(entry.created_at) > REVIEW_CHALLENGE_TTL;
            let same = entry.token.ct_eq(&token);
            if expired {
                evicted.push(entry);
            } else if same && matched.is_none() {
                matched = Some(entry.payload);
            } else {
                kept.push(entry);
            }
        }
        self.entries = kept;
        (matched, evicted)
    }

    pub(super) fn clear(&mut self) -> Vec<PendingTaskmasterEntry<T>> {
        std::mem::take(&mut self.entries)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(PartialEq, Eq)]
struct EffectiveRoute {
    runtime_root: PathBuf,
    generation: u64,
    settings: TaskmasterSettings,
    selection: TaskmasterSelection,
    model: String,
    reasoning_effort: Option<String>,
    native: NativeRevision,
}

impl EffectiveRoute {
    fn capture(
        state: &AppState,
        runtime: &TaskmasterRuntime,
        workspace: &Path,
        purpose: Purpose,
    ) -> Result<Self, Error> {
        if purpose == Purpose::Peon {
            return Err(Error::Invalid);
        }
        // Check global Brain analysis CLI selection first (`codex` / `claude-code`)
        // because `brain_analysis.rs` evaluates global settings and `background_brain_analysis`.
        if let Some(mut cli_snapshot) = runtime.brain_analysis_privacy_snapshot(workspace, true) {
            if let Some(selection) = cli_snapshot.settings.selection.clone() {
                if matches!(selection.provider.as_str(), "codex" | "claude-code") {
                    if purpose == Purpose::TaskmasterBackground
                        && !cli_snapshot.settings.background_brain_analysis
                    {
                        return Err(Error::Unavailable);
                    }
                    let config = resolve_brain_config(state, Some(&selection))
                        .map_err(|_| Error::Unavailable)?;
                    if selection.provider != config.profile.id() || !safe_text(&config.model, 512) {
                        return Err(Error::Invalid);
                    }
                    let bind_provider = TaskmasterRuntime::bind_ready_evaluation_provider;
                    #[cfg(all(
                        windows,
                        target_arch = "x86_64",
                        feature = "windows-brain-qualification"
                    ))]
                    let bind_provider =
                        if crate::taskmaster::brain_analysis::registered_fixture_enabled() {
                            TaskmasterRuntime::bind_ready_registered_brain_fixture
                        } else {
                            bind_provider
                        };
                    bind_provider(runtime, &state.harness_store, workspace, &mut cli_snapshot)
                        .map_err(|_| Error::Unavailable)?;
                    let native = cli_snapshot
                        .native_revision
                        .take()
                        .ok_or(Error::Unavailable)?;
                    if native.profile != config.profile || cli_snapshot.custom_inference.is_some() {
                        return Err(Error::Unavailable);
                    }
                    return Ok(Self {
                        runtime_root: runtime.root_path().to_path_buf(),
                        generation: cli_snapshot.generation,
                        settings: cli_snapshot.settings,
                        selection,
                        model: config.model,
                        reasoning_effort: config.reasoning_effort,
                        native,
                    });
                }
            }
        }

        let mut snapshot = match purpose {
            Purpose::TaskmasterManual => runtime.manual_evaluation_snapshot(workspace),
            Purpose::TaskmasterBackground => runtime.evaluation_snapshot(workspace),
            Purpose::Peon => return Err(Error::Invalid),
        }
        .ok_or(Error::Unavailable)?;
        let selection = snapshot
            .settings
            .selection
            .clone()
            .ok_or(Error::Unavailable)?;
        if selection.provider != "ollama" || selection.reasoning_effort.is_some() {
            return Err(Error::Unavailable);
        }
        if !safe_text(&selection.model, 512)
            || !selection
                .ollama_base_url
                .as_deref()
                .is_some_and(|origin| safe_text(origin, 2048))
            || snapshot.settings.excluded_paths.len() > 64
            || !snapshot
                .settings
                .excluded_paths
                .iter()
                .all(|path| safe_text(path, 512))
        {
            return Err(Error::Invalid);
        }
        // Reuse the existing provider catalog and native binding path; a custom
        // adapter named like a built-in route must not inherit Ollama authority.
        runtime
            .bind_ready_evaluation_provider(&state.harness_store, workspace, &mut snapshot)
            .map_err(|_| Error::Unavailable)?;
        let native = snapshot.native_revision.take().ok_or(Error::Unavailable)?;
        if native.profile != NativeProfile::Ollama || snapshot.custom_inference.is_some() {
            return Err(Error::Unavailable);
        }
        let model = selection.model.clone();
        Ok(Self {
            runtime_root: runtime.root_path().to_path_buf(),
            generation: snapshot.generation,
            settings: snapshot.settings,
            selection,
            model,
            reasoning_effort: None,
            native,
        })
    }
}

struct PreparedTaskmasterCliRoute {
    profile: NativeProfile,
    resolved: ResolvedCliExecutable,
    transport_fingerprint: String,
    verified_fingerprint: String,
}

impl PreparedTaskmasterCliRoute {
    fn prepare(
        state: &AppState,
        profile: NativeProfile,
        model: &str,
        reasoning_effort: Option<&str>,
    ) -> Result<Self, Error> {
        let command = profile.cli_command().ok_or(Error::Invalid)?;
        let resolved = state
            .brain_analysis
            .resolve_executable(profile)
            .map_err(|_| Error::Unavailable)?;
        let invocation_text = resolved.invocation_path().to_str().ok_or(Error::Invalid)?;
        let canonical_text = resolved.canonical_path().to_str().ok_or(Error::Invalid)?;
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Record<'a> {
            version: &'static str,
            provider: &'a str,
            command: &'a str,
            invocation_path: &'a str,
            resolved_executable: &'a str,
            model: &'a str,
            reasoning_effort: Option<&'a str>,
            registered_codex_identity: Option<&'a str>,
        }
        let fingerprint = |verified: bool| {
            serde_json::to_vec(&Record {
                version: if verified {
                    "taskmaster-brain-verified-cli-v1"
                } else {
                    "taskmaster-brain-cli-v1"
                },
                provider: profile.id(),
                command,
                invocation_path: invocation_text,
                resolved_executable: if verified {
                    super::codex_policy::product(profile.id())
                } else {
                    canonical_text
                },
                model,
                reasoning_effort,
                registered_codex_identity: resolved.registered_codex_identity(),
            })
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            .map_err(|_| Error::Invalid)
        };
        let transport_fingerprint = fingerprint(false)?;
        let verified_fingerprint = fingerprint(true)?;
        Ok(Self {
            profile,
            resolved,
            transport_fingerprint,
            verified_fingerprint,
        })
    }

    fn transport_fingerprint(&self) -> &str {
        &self.transport_fingerprint
    }

    fn check_current(&self, state: &AppState) -> Result<(), Error> {
        if !self.resolved.is_current() {
            return Err(Error::Conflict);
        }
        let current = state
            .brain_analysis
            .resolve_executable(self.profile)
            .map_err(|_| Error::Unavailable)?;
        if current != self.resolved {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Strictly in-memory check safe to call while holding `projection_lock`,
    /// `HarnessStore`, `PersistenceGuard`, and `TaskmasterRuntime.data`.
    /// Filesystem/PATH executable re-verification runs outside locks in
    /// `check_current()` immediately beforehand, and Windows launch also
    /// verifies the suspended child handle via `verify_child_handle`.
    fn check_in_memory_policy(&self) -> Result<(), Error> {
        Ok(())
    }
}

enum PreparedTaskmasterTransport {
    Ollama(QualifiedRoute),
    Cli(PreparedTaskmasterCliRoute),
}

pub(crate) struct PreparedTaskmasterRoute {
    pub(super) policy: super::codex_policy::Policy,
    workspace: AdoptedWorkspace,
    purpose: Purpose,
    effective: EffectiveRoute,
    transport: PreparedTaskmasterTransport,
}

impl PreparedTaskmasterRoute {
    /// The caller supplies its existing Taskmaster runtime owner, never a
    /// renderer path or settings object. Missing origins or unavailable CLI
    /// executables fail closed.
    pub(crate) fn capture(
        state: &AppState,
        runtime: &TaskmasterRuntime,
        purpose: Purpose,
    ) -> Result<Self, Error> {
        let workspace = AdoptedWorkspace::capture(state)?;
        let effective = EffectiveRoute::capture(
            state,
            runtime,
            Path::new(workspace.scope().canonical_path()),
            purpose,
        )?;
        let transport = match effective.native.profile {
            NativeProfile::Ollama => {
                let origin = effective
                    .selection
                    .ollama_base_url
                    .as_deref()
                    .ok_or(Error::Unavailable)?;
                PreparedTaskmasterTransport::Ollama(
                    QualifiedRoute::prepare(origin).map_err(route_error)?,
                )
            }
            NativeProfile::Codex | NativeProfile::Claude => {
                PreparedTaskmasterTransport::Cli(PreparedTaskmasterCliRoute::prepare(
                    state,
                    effective.native.profile,
                    &effective.model,
                    effective.reasoning_effort.as_deref(),
                )?)
            }
        };
        let prepared = Self {
            policy: Default::default(),
            workspace,
            purpose,
            effective,
            transport,
        };
        prepared.revalidate(state, runtime)?;
        Ok(prepared)
    }

    pub(crate) fn revalidate(
        &self,
        state: &AppState,
        runtime: &TaskmasterRuntime,
    ) -> Result<(), Error> {
        self.policy.current()?;
        self.workspace.revalidate(state)?;
        if self.effective
            != EffectiveRoute::capture(
                state,
                runtime,
                Path::new(self.workspace.scope().canonical_path()),
                self.purpose,
            )?
        {
            return Err(Error::Conflict);
        }
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(route) => {
                route.check_current().map_err(route_error)?;
            }
            PreparedTaskmasterTransport::Cli(route) => {
                route.check_current(state)?;
            }
        }
        self.workspace.check_same_owner(state)
    }

    pub(crate) fn purpose(&self) -> Purpose {
        self.purpose
    }
    pub(crate) fn workspace_scope(&self) -> &WorkspaceScope {
        self.workspace.scope()
    }
    pub(crate) fn provider(&self) -> &'static str {
        self.effective.native.profile.id()
    }
    pub(crate) fn model(&self) -> &str {
        &self.effective.model
    }
    pub(crate) fn reasoning_effort(&self) -> Option<&str> {
        self.effective.reasoning_effort.as_deref()
    }
    pub(crate) fn endpoint(&self) -> Option<&str> {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(route) => Some(route.origin()),
            PreparedTaskmasterTransport::Cli(_) => None,
        }
    }
    pub(crate) fn execution(&self) -> Execution {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(route) => route.execution(),
            PreparedTaskmasterTransport::Cli(_) => Execution::Unknown,
        }
    }
    pub(crate) fn transport_fingerprint(&self) -> &str {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(route) => route.transport_fingerprint(),
            PreparedTaskmasterTransport::Cli(route) => route.transport_fingerprint(),
        }
    }
    pub(crate) fn context(&self) -> Context {
        match &self.transport {
            PreparedTaskmasterTransport::Cli(_) => Context::SourceCode,
            PreparedTaskmasterTransport::Ollama(_) => match self.effective.settings.context_level {
                ContextLevel::SessionObservations => Context::SessionObservations,
                ContextLevel::WorkflowContext => Context::Workflow,
                ContextLevel::SourceCode => Context::SourceCode,
            },
        }
    }
    pub(crate) fn exclusions(&self) -> &[String] {
        match &self.transport {
            PreparedTaskmasterTransport::Cli(_) => &[],
            PreparedTaskmasterTransport::Ollama(_) => &self.effective.settings.excluded_paths,
        }
    }
    pub(crate) fn disclosure_version(&self) -> u32 {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(_) => TASKMASTER_DISCLOSURE_VERSION,
            PreparedTaskmasterTransport::Cli(_) => TASKMASTER_CLI_DISCLOSURE_VERSION,
        }
    }
    pub(super) fn is_cli(&self) -> bool {
        matches!(self.transport, PreparedTaskmasterTransport::Cli(_))
    }
    pub(super) fn resolved_cli_config_and_executable(
        &self,
    ) -> Option<(ResolvedConfig, ResolvedCliExecutable)> {
        match &self.transport {
            PreparedTaskmasterTransport::Cli(route) => Some((
                ResolvedConfig {
                    profile: route.profile,
                    model: self.effective.model.clone(),
                    reasoning_effort: self.effective.reasoning_effort.clone(),
                },
                match self.policy.executable() {
                    Some(path) => ResolvedCliExecutable::from_path(path).ok()?,
                    None => route.resolved.clone(),
                },
            )),
            PreparedTaskmasterTransport::Ollama(_) => None,
        }
    }
    fn background_enabled_in_settings(&self) -> bool {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(_) => self.effective.settings.enabled,
            PreparedTaskmasterTransport::Cli(_) => {
                self.effective.settings.background_brain_analysis
            }
        }
    }

    fn runtime_root(&self) -> &Path {
        &self.effective.runtime_root
    }

    pub(super) fn native_expectation(&self) -> NativePrivacyRouteExpectation<'_> {
        NativePrivacyRouteExpectation {
            workspace: Path::new(self.workspace.scope().canonical_path()),
            generation: self.effective.generation,
            settings: &self.effective.settings,
            native: &self.effective.native,
            allow_disabled: self.purpose == Purpose::TaskmasterManual,
        }
    }

    pub(super) fn check_in_memory_route_policy(&self) -> Result<(), Error> {
        match &self.transport {
            PreparedTaskmasterTransport::Ollama(route) => {
                route.check_current().map_err(route_error)
            }
            PreparedTaskmasterTransport::Cli(route) => route.check_in_memory_policy(),
        }
    }

    pub(super) fn check_workspace_owner(&self, state: &AppState) -> Result<(), Error> {
        self.workspace.check_same_owner(state)
    }

    fn eligible(&self, state: &AppState) -> bool {
        let PreparedTaskmasterTransport::Cli(cli) = &self.transport else {
            return false;
        };
        super::codex_policy::eligible(
            state,
            self.provider(),
            cli.profile.cli_command().unwrap_or_default(),
            cli.resolved.invocation_path(),
        )
    }

    pub(super) fn verify_updates(
        &mut self,
        state: &AppState,
        store: &super::Store,
    ) -> Result<(), Error> {
        if !self.eligible(state) {
            return Err(Error::Conflict);
        }
        let PreparedTaskmasterTransport::Cli(cli) = &self.transport else {
            return Err(Error::Invalid);
        };
        self.policy.load(
            store,
            cli.resolved.invocation_path(),
            cli.resolved.canonical_path(),
        )
    }

    pub(super) fn inspect_updates(
        &mut self,
        state: &AppState,
        store: &super::Store,
    ) -> Result<bool, Error> {
        self.inspect_preview_updates(state, store, &mut None)
    }

    fn inspect_preview_updates(
        &mut self,
        state: &AppState,
        store: &super::Store,
        shared: &mut Option<super::codex_policy::Policy>,
    ) -> Result<bool, Error> {
        if !self.eligible(state) {
            return Err(Error::Conflict);
        }
        store.verified_status(&self.binding()?, || {
            if let Some(policy) = shared.take() {
                policy.current()?;
                self.policy = policy;
            } else {
                self.verify_updates(state, store)?;
                *shared = Some(self.policy.for_preview());
            }
            let binding = self.binding()?;
            Ok((std::mem::take(&mut self.policy), binding))
        })
    }

    pub(super) fn saved_binding(
        &mut self,
        state: &AppState,
        store: &super::Store,
    ) -> Result<Binding, Error> {
        let exact = self.binding()?;
        if !store.wants_updates(&exact)? {
            return Ok(exact);
        }
        self.verify_updates(state, store)?;
        self.binding()
    }

    pub(crate) fn binding(&self) -> Result<Binding, Error> {
        let mut binding = Binding {
            workspace: self.workspace.scope().clone(),
            purpose: self.purpose,
            provider: self.provider().into(),
            transport_fingerprint: self.transport_fingerprint().into(),
            model: self.model().into(),
            endpoint: self.endpoint().map(str::to_owned),
            execution: self.execution(),
            context: self.context(),
            exclusions: self.exclusions().to_vec(),
            disclosure_version: self.disclosure_version(),
        };
        if self.policy.verified() {
            let PreparedTaskmasterTransport::Cli(cli) = &self.transport else {
                return Err(Error::Invalid);
            };
            binding.disclosure_version = 3;
            binding.transport_fingerprint = cli.verified_fingerprint.clone();
        }
        if !binding.valid() {
            return Err(Error::Invalid);
        }
        Ok(binding)
    }
}

/// Version 1 reflects the code-owned Ollama Taskmaster workspace-observation,
/// recommendation, rollup, catalog, and repository-context bounds.
const TASKMASTER_DISCLOSURE_VERSION: u32 = 1;
/// Version 2 reflects read-only Brain analysis CLI routes (`codex` /
/// `claude-code`), where the CLI directly inspects the workspace read-only
/// without sidecar file/byte/exclusion caps.
const TASKMASTER_CLI_DISCLOSURE_VERSION: u32 = 2;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskmasterOllamaContextLimits {
    max_workflow_observations: usize,
    max_proposed_recommendations: usize,
    includes_rollup_snapshots: bool,
    max_rollup_input_bytes: usize,
    repository_files_enabled: bool,
    max_files: usize,
    max_single_file_bytes: usize,
    max_range_bytes: usize,
    max_ranges: usize,
    max_total_bytes: usize,
    max_depth: usize,
    max_paths: usize,
    max_catalog_paths: usize,
    max_catalog_bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskmasterCliContextLimits {
    mode: &'static str,
    reasoning_effort: Option<String>,
    max_workflow_observations: usize,
    max_observation_description_chars: usize,
    max_observation_evidence_chars: usize,
    embedded_brain_page_budget_bytes: usize,
    max_background_runs_per_day: u32,
    background_cooldown_minutes: i64,
    cli_direct_read_only_repository_inspection: bool,
    sidecar_file_caps_enforced: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum TaskmasterContextLimits {
    Ollama(TaskmasterOllamaContextLimits),
    Cli(TaskmasterCliContextLimits),
}

impl TaskmasterContextLimits {
    fn for_route(route: &PreparedTaskmasterRoute) -> Self {
        match &route.transport {
            PreparedTaskmasterTransport::Cli(_) => {
                let automatic = route.purpose() == Purpose::TaskmasterBackground;
                Self::Cli(TaskmasterCliContextLimits {
                    mode: "cli_read_only",
                    reasoning_effort: route.reasoning_effort().map(str::to_owned),
                    max_workflow_observations: MAX_PROMPT_OBSERVATIONS,
                    max_observation_description_chars: MAX_OBSERVATION_DESCRIPTION_CHARS,
                    max_observation_evidence_chars: MAX_OBSERVATION_EVIDENCE_CHARS,
                    embedded_brain_page_budget_bytes: EMBEDDED_BRAIN_PAGE_BUDGET_BYTES,
                    max_background_runs_per_day: if automatic {
                        DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY
                    } else {
                        0
                    },
                    background_cooldown_minutes: if automatic {
                        BACKGROUND_COOLDOWN_MINUTES
                    } else {
                        0
                    },
                    cli_direct_read_only_repository_inspection: true,
                    sidecar_file_caps_enforced: false,
                })
            }
            PreparedTaskmasterTransport::Ollama(_) => {
                Self::Ollama(TaskmasterOllamaContextLimits::for_purpose_and_context(
                    route.purpose(),
                    route.context(),
                ))
            }
        }
    }
}

impl TaskmasterOllamaContextLimits {
    fn for_purpose_and_context(purpose: Purpose, context: Context) -> Self {
        if context == Context::SessionObservations {
            Self {
                max_workflow_observations: MAX_RECENT_WORKFLOW_OBSERVATIONS,
                max_proposed_recommendations: MAX_PROPOSED_RECOMMENDATIONS,
                includes_rollup_snapshots: true,
                max_rollup_input_bytes: MAX_ROLLUP_INPUT_BYTES,
                repository_files_enabled: false,
                max_files: 0,
                max_single_file_bytes: 0,
                max_range_bytes: 0,
                max_ranges: 0,
                max_total_bytes: 0,
                max_depth: 0,
                max_paths: 0,
                max_catalog_paths: 0,
                max_catalog_bytes: 0,
            }
        } else if purpose == Purpose::TaskmasterManual {
            // Manual Taskmaster covers evaluator, assessment, readiness, and
            // progressive improvement investigation (which may read multiple
            // 8 KiB ranges from one file up to the total 64 KiB budget and
            // includes the bounded repository path catalog).
            Self {
                max_workflow_observations: MAX_ASSESSMENT_WORKFLOW_OBSERVATIONS,
                max_proposed_recommendations: MAX_PROPOSED_RECOMMENDATIONS,
                includes_rollup_snapshots: true,
                max_rollup_input_bytes: MAX_ROLLUP_INPUT_BYTES,
                repository_files_enabled: true,
                max_files: MAX_FILES.max(IMPROVEMENT_MAX_FILES),
                max_single_file_bytes: MAX_FILE_BYTES.max(IMPROVEMENT_MAX_BYTES),
                max_range_bytes: MAX_FILE_BYTES.max(IMPROVEMENT_MAX_RANGE_BYTES),
                max_ranges: MAX_FILES.max(IMPROVEMENT_MAX_RANGES),
                max_total_bytes: MAX_TOTAL_BYTES.max(IMPROVEMENT_MAX_BYTES),
                max_depth: MAX_DEPTH,
                max_paths: MAX_PATHS,
                max_catalog_paths: MAX_CATALOG_PATHS,
                max_catalog_bytes: MAX_CATALOG_BYTES,
            }
        } else {
            Self {
                max_workflow_observations: MAX_RECENT_WORKFLOW_OBSERVATIONS,
                max_proposed_recommendations: MAX_PROPOSED_RECOMMENDATIONS,
                includes_rollup_snapshots: true,
                max_rollup_input_bytes: MAX_ROLLUP_INPUT_BYTES,
                repository_files_enabled: true,
                max_files: MAX_FILES,
                max_single_file_bytes: MAX_FILE_BYTES,
                max_range_bytes: MAX_FILE_BYTES,
                max_ranges: MAX_FILES,
                max_total_bytes: MAX_TOTAL_BYTES,
                max_depth: MAX_DEPTH,
                max_paths: MAX_PATHS,
                max_catalog_paths: 0,
                max_catalog_bytes: 0,
            }
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskmasterPurposeDisclosure<'a> {
    purpose: Purpose,
    automatic: bool,
    provider: &'static str,
    model: &'a str,
    endpoint: Option<&'a str>,
    execution: Execution,
    context: Context,
    exclusions: &'a [String],
    disclosure_version: u32,
    includes_signed_reference_knowledge: bool,
    existing_workflow_approval_gates_retained: bool,
    context_limits: TaskmasterContextLimits,
}

impl<'a> TaskmasterPurposeDisclosure<'a> {
    fn from_route(route: &'a PreparedTaskmasterRoute) -> Self {
        let automatic = route.purpose() == Purpose::TaskmasterBackground;
        Self {
            purpose: route.purpose(),
            automatic,
            provider: route.provider(),
            model: route.model(),
            endpoint: route.endpoint(),
            execution: route.execution(),
            context: route.context(),
            exclusions: route.exclusions(),
            disclosure_version: route.disclosure_version(),
            includes_signed_reference_knowledge: true,
            existing_workflow_approval_gates_retained: true,
            context_limits: TaskmasterContextLimits::for_route(route),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskmasterDisclosurePreview<'a> {
    state: &'static str,
    dispatch_integration: &'static str,
    workspace: &'a str,
    manual: Option<TaskmasterPurposeDisclosure<'a>>,
    background: Option<TaskmasterPurposeDisclosure<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskmasterReviewChallengeView<'a> {
    state: &'static str,
    dispatch_integration: &'static str,
    workspace: &'a str,
    #[serde(flatten)]
    disclosure: TaskmasterPurposeDisclosure<'a>,
    expected_revision: Option<Revision>,
    review_token: TaskmasterReviewToken,
}

fn taskmaster_runtime_for_privacy(state: &AppState) -> Result<TaskmasterRuntime, Error> {
    #[cfg(test)]
    let root = {
        let guard = state.workspace.lock().map_err(|_| Error::Unavailable)?;
        guard
            .as_ref()
            .ok_or(Error::Unavailable)?
            .metadata
            .root_path()
            .join("taskmaster")
    };
    #[cfg(not(test))]
    let root = {
        let _ = state;
        crate::taskmaster::runtime::taskmaster_global_dir().ok_or(Error::Unavailable)?
    };
    Ok(TaskmasterRuntime::open(root))
}

fn capture_optional(
    state: &AppState,
    runtime: &TaskmasterRuntime,
    purpose: Purpose,
) -> Result<Option<PreparedTaskmasterRoute>, Error> {
    match PreparedTaskmasterRoute::capture(state, runtime, purpose) {
        Ok(route) => {
            if let Some(endpoint) = route.endpoint() {
                if !safe_text(endpoint, 2048) {
                    return Err(Error::Invalid);
                }
            }
            Ok(Some(route))
        }
        Err(Error::Conflict) => Err(Error::Conflict),
        Err(Error::Unavailable | Error::Invalid | Error::Limit | Error::RecoveryRequired(_)) => {
            Ok(None)
        }
    }
}

/// Read-only desktop preview for the current adopted workspace's Taskmaster
/// (Ollama or Brain analysis CLI) manual and background disclosures. No
/// approval token or grant is constructed.
pub(crate) fn preview_taskmaster(state: &AppState) -> Result<serde_json::Value, Error> {
    let runtime = taskmaster_runtime_for_privacy(state)?;
    preview_taskmaster_with_runtime(state, &runtime)
}

fn preview_taskmaster_with_runtime(
    state: &AppState,
    runtime: &TaskmasterRuntime,
) -> Result<serde_json::Value, Error> {
    let mut manual = capture_optional(state, runtime, Purpose::TaskmasterManual)?;
    let mut background = capture_optional(state, runtime, Purpose::TaskmasterBackground)?;
    let workspace = match (&manual, &background) {
        (Some(m), Some(b)) => {
            if m.workspace_scope() != b.workspace_scope()
                || m.effective != b.effective
                || m.transport_fingerprint() != b.transport_fingerprint()
            {
                return Err(Error::Conflict);
            }
            m.workspace_scope().canonical_path()
        }
        (Some(route), None) => {
            if route.background_enabled_in_settings() {
                return Err(Error::Conflict);
            }
            route.workspace_scope().canonical_path()
        }
        (None, Some(_)) => return Err(Error::Conflict),
        (None, None) => return Err(Error::Unavailable),
    };
    let mut preview = serde_json::to_value(TaskmasterDisclosurePreview {
        state: "preview-only",
        dispatch_integration: "active",
        workspace,
        manual: manual.as_ref().map(TaskmasterPurposeDisclosure::from_route),
        background: background
            .as_ref()
            .map(TaskmasterPurposeDisclosure::from_route),
    })
    .map_err(|_| Error::Invalid)?;
    let store = state.providers.privacy_authority();
    // Both exact transport fingerprints (including launcher and canonical path)
    // were matched above. Keep reuse local to these two display checks.
    let mut shared = None;
    for (field, policy_field, route) in [
        ("manualAuthorization", "manualCodexPolicy", &mut manual),
        (
            "backgroundAuthorization",
            "backgroundCodexPolicy",
            &mut background,
        ),
    ] {
        if let Some(route) = route {
            let (status, policy) =
                super::codex_policy::preview(store.as_deref(), &route.binding()?, |store| {
                    route.inspect_preview_updates(state, store, &mut shared)
                });
            preview[field] = status.into();
            if let Some(policy) = policy {
                let key = if route.provider() == "claude-code" {
                    if field == "manualAuthorization" {
                        "manualClaudePolicy"
                    } else {
                        "backgroundClaudePolicy"
                    }
                } else {
                    policy_field
                };
                preview[key] = policy.into();
            }
        }
    }
    if let Some(route) = &manual {
        route.revalidate(state, runtime)?;
    }
    if let Some(route) = &background {
        route.revalidate(state, runtime)?;
    }
    Ok(preview)
}

/// Prepare a single-use, memory-only Taskmaster reviewed-disclosure challenge
/// for exactly one Taskmaster purpose (`TaskmasterManual` or
/// `TaskmasterBackground`), bound to the current adopted workspace, qualified
/// Ollama route, effective settings, and authority document revision. Does not
/// create a grant or activate live dispatch.
pub(crate) fn prepare_taskmaster_review(
    state: &AppState,
    purpose: Purpose,
) -> Result<serde_json::Value, Error> {
    review_taskmaster_policy(state, purpose, None)
}

pub(crate) fn review_taskmaster_policy(
    state: &AppState,
    purpose: Purpose,
    updates: Option<&str>,
) -> Result<serde_json::Value, Error> {
    if !matches!(
        purpose,
        Purpose::TaskmasterManual | Purpose::TaskmasterBackground
    ) {
        return Err(Error::Invalid);
    }
    let store = state
        .providers
        .privacy_authority()
        .ok_or(Error::Unavailable)?;
    if store.locally_denied() {
        return Err(Error::Unavailable);
    }
    let snapshot = match store.inspect() {
        Ok(snapshot) => snapshot,
        Err(Error::Invalid) => return Err(Error::Conflict),
        Err(error) => return Err(error),
    };
    let runtime = taskmaster_runtime_for_privacy(state)?;
    let mut route = PreparedTaskmasterRoute::capture(state, &runtime, purpose)?;
    if let Some(provider) = updates {
        if route.provider() != provider {
            return Err(Error::Conflict);
        }
        route.verify_updates(state, &store)?;
    }
    let binding = route.binding()?;
    let token = TaskmasterReviewToken::generate()?;
    let mut view = serde_json::to_value(TaskmasterReviewChallengeView {
        state: "review-ready",
        dispatch_integration: "active",
        workspace: route.workspace_scope().canonical_path(),
        disclosure: TaskmasterPurposeDisclosure::from_route(&route),
        expected_revision: snapshot.revision,
        review_token: token,
    })
    .map_err(|_| Error::Invalid)?;
    super::codex_policy::describe(
        &mut view,
        &route.policy,
        route.provider(),
        route.eligible(state),
        binding.disclosure_version,
    )?;
    route.revalidate(state, &runtime)?;
    if store.locally_denied() {
        return Err(Error::Unavailable);
    }
    let rechecked = match store.inspect() {
        Ok(snapshot) => snapshot,
        Err(Error::Invalid) => return Err(Error::Conflict),
        Err(error) => return Err(error),
    };
    if rechecked.revision != snapshot.revision {
        return Err(Error::Conflict);
    }
    route.policy.park_review();
    store.insert_pending_taskmaster_review(
        token,
        Instant::now(),
        PendingTaskmasterReview {
            expected_revision: snapshot.revision,
            route,
            binding,
        },
    )?;
    Ok(view)
}

/// Consume a single-use Taskmaster reviewed-disclosure challenge and atomically
/// write the single-purpose Taskmaster grant under `projection_lock ->
/// HarnessStore -> PersistenceGuard -> TaskmasterRuntime.data -> innermost
/// Store`. Live Taskmaster dispatch remains unintegrated.
pub(crate) fn approve_taskmaster_review(
    state: &AppState,
    expected_purpose: Purpose,
    expected_revision: Option<Revision>,
    review_token: TaskmasterReviewToken,
) -> Result<Snapshot, Error> {
    if !matches!(
        expected_purpose,
        Purpose::TaskmasterManual | Purpose::TaskmasterBackground
    ) {
        return Err(Error::Invalid);
    }
    let store = state
        .providers
        .privacy_authority()
        .ok_or(Error::Unavailable)?;
    if store.locally_denied() {
        store.clear_pending_taskmaster_reviews();
        return Err(Error::Unavailable);
    }
    let mut pending = store
        .take_pending_taskmaster_review(review_token, Instant::now())?
        .ok_or(Error::Conflict)?;
    if pending.expected_revision != expected_revision || pending.route.purpose() != expected_purpose
    {
        return Err(Error::Conflict);
    }
    let runtime = taskmaster_runtime_for_privacy(state)?;
    if runtime.root_path() != pending.route.runtime_root() {
        return Err(Error::Conflict);
    }
    // Revalidate workspace/settings/CLI executable outside `projection_lock`
    // and Taskmaster locks so filesystem/PATH probes never block other owners.
    if pending.route.policy.needs_recheck() {
        pending.route.verify_updates(state, &store)?;
    }
    pending.route.revalidate(state, &runtime)?;
    // Hold the workspace-adoption fence across Taskmaster owner revalidation
    // and authority commit so a concurrent workspace switch/reopen, harness
    // override, or Taskmaster settings mutation cannot race with `store.approve`.
    let _projection = state
        .lock_projection_fence_result(crate::input_fence_metrics::FenceHolder::Other)
        .map_err(|_| Error::Unavailable)?;
    pending.route.check_workspace_owner(state)?;
    let binding = pending.binding;
    let expected = pending.route.native_expectation();
    let locked = runtime
        .with_current_native_privacy_route(&state.harness_store, &expected, || {
            pending.route.check_in_memory_route_policy()?;
            pending.route.check_workspace_owner(state)?;
            match pending
                .route
                .policy
                .approve(&store, expected_revision, binding.clone())
            {
                Ok(snapshot) => Ok(snapshot),
                // `binding` was already validated at review capture time;
                // `Error::Invalid` here indicates corrupt on-disk authority
                // state requiring recovery rather than a bad request payload.
                Err(Error::Invalid) => Err(Error::Conflict),
                Err(error) => Err(error),
            }
        })
        .map_err(|_| Error::Unavailable)?;
    locked.ok_or(Error::Conflict)?
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskmasterRevocationScope {
    None,
    BackgroundOnly,
    ManualAndBackground,
}

fn manual_scope_changed(old: &TaskmasterSettings, next: &TaskmasterSettings) -> bool {
    old.selection != next.selection
        || old.context_level != next.context_level
        || old.excluded_paths != next.excluded_paths
}

fn background_trigger_changed(old: &TaskmasterSettings, next: &TaskmasterSettings) -> bool {
    old.enabled != next.enabled
        || old.background_brain_analysis != next.background_brain_analysis
        || old.daily_evaluation_limit != next.daily_evaluation_limit
        || old.min_interval_minutes != next.min_interval_minutes
}

fn required_revocation(
    previous: Option<&TaskmasterSettings>,
    next: &TaskmasterSettings,
) -> TaskmasterRevocationScope {
    let Some(old) = previous else {
        // Missing or unreadable durable settings.json cannot prove unchanged
        // preferences; fail safe by revoking both Taskmaster purposes.
        return TaskmasterRevocationScope::ManualAndBackground;
    };
    if manual_scope_changed(old, next) {
        return TaskmasterRevocationScope::ManualAndBackground;
    }
    let mut background_only = background_trigger_changed(old, next);
    for workspace in old
        .workspace_overrides
        .keys()
        .chain(next.workspace_overrides.keys())
    {
        let eff_old = effective_settings(old, workspace);
        let eff_next = effective_settings(next, workspace);
        if manual_scope_changed(&eff_old, &eff_next) {
            return TaskmasterRevocationScope::ManualAndBackground;
        }
        if background_trigger_changed(&eff_old, &eff_next) {
            background_only = true;
        }
    }
    if background_only {
        TaskmasterRevocationScope::BackgroundOnly
    } else {
        TaskmasterRevocationScope::None
    }
}

/// Revoke affected Taskmaster grants before persisting changed Taskmaster
/// settings. Caller must hold the Taskmaster settings persistence owner and
/// must not persist settings or ledger updates on any error. Authority is the
/// innermost lock.
pub(crate) fn revoke_taskmaster_for_settings_change(
    state: &AppState,
    previous: Option<&TaskmasterSettings>,
    next: &TaskmasterSettings,
) -> Result<(), Error> {
    let scope = required_revocation(previous, next);
    if scope == TaskmasterRevocationScope::None {
        return Ok(());
    }
    let Some(store) = state.providers.privacy_authority() else {
        #[cfg(test)]
        return Ok(()); // Ordinary Taskmaster fixtures have no real profile store.
        #[cfg(not(test))]
        return Err(Error::Unavailable);
    };
    // Even a failed inspection must enter the revoke owner so an unsuccessful
    // denial retains the local fence. An unobserved existing document cannot
    // match the missing-document revision.
    let expected = store
        .inspect()
        .map(|snapshot| snapshot.revision)
        .unwrap_or(None);
    match scope {
        TaskmasterRevocationScope::None => Ok(()),
        TaskmasterRevocationScope::BackgroundOnly => store
            .revoke_purpose(expected, Purpose::TaskmasterBackground)
            .map(|_| ()),
        TaskmasterRevocationScope::ManualAndBackground => {
            store.revoke_taskmaster(expected).map(|_| ())
        }
    }
}
