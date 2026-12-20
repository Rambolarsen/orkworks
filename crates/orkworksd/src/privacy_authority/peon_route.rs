//! Join of the actual adopted workspace and current applied Peon route
//! (direct Ollama HTTP or resolved CLI process), plus reviewed-disclosure
//! consent challenges and atomic Peon grant approval. Live Peon dispatch uses
//! this owner via `peon_dispatch`.
use super::{
    ollama_route::{QualifiedRoute, RouteError},
    safe_text, Binding, Context, Error, Execution, Purpose, Revision, Snapshot, WorkspaceScope,
};
use crate::{
    harness::definition::PromptTransport,
    providers::{PeonPrivacySelection, PeonPrivacyTransport},
    workspace_runtime::WorkspaceIdentity,
    AppState,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) const MAX_PENDING_REVIEWS: usize = 4;
pub(super) const REVIEW_CHALLENGE_TTL: Duration = Duration::from_secs(300);

/// Single-use, memory-only opaque challenge returned by
/// `POST /settings/privacy/peon-disclosure/review`. Never persisted or reused.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct PeonReviewToken([u8; 32]);

impl PartialEq for PeonReviewToken {
    fn eq(&self, other: &Self) -> bool {
        self.ct_eq(other)
    }
}

impl Eq for PeonReviewToken {}

impl fmt::Debug for PeonReviewToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PeonReviewToken([redacted])")
    }
}

impl PeonReviewToken {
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

pub(super) struct PendingPeonReview {
    expected_revision: Option<Revision>,
    route: PreparedPeonRoute,
    binding: Binding,
}

pub(super) struct PendingEntry<T> {
    token: PeonReviewToken,
    created_at: Instant,
    payload: T,
}

pub(super) struct PendingReviews<T = PendingPeonReview> {
    entries: Vec<PendingEntry<T>>,
}

impl<T> Default for PendingReviews<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<T> PendingReviews<T> {
    pub(super) fn insert(
        &mut self,
        token: PeonReviewToken,
        now: Instant,
        payload: T,
    ) -> Vec<PendingEntry<T>> {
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
        kept.push(PendingEntry {
            token,
            created_at: now,
            payload,
        });
        self.entries = kept;
        evicted
    }

    pub(super) fn take(
        &mut self,
        token: PeonReviewToken,
        now: Instant,
    ) -> (Option<T>, Vec<PendingEntry<T>>) {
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

    pub(super) fn clear(&mut self) -> Vec<PendingEntry<T>> {
        std::mem::take(&mut self.entries)
    }

    #[cfg(test)]
    pub(super) fn insert_for_tests(&mut self, token: PeonReviewToken, now: Instant, payload: T) {
        let _ = self.insert(token, now, payload);
    }

    #[cfg(test)]
    pub(super) fn take_for_tests(&mut self, token: PeonReviewToken, now: Instant) -> Option<T> {
        self.take(token, now).0
    }
}

pub(super) struct AdoptedWorkspace {
    identity: Arc<WorkspaceIdentity>,
    metadata_root: PathBuf,
    instance: u64,
    scope: WorkspaceScope,
}

impl AdoptedWorkspace {
    pub(super) fn capture(state: &AppState) -> Result<Self, Error> {
        let (identity, metadata_root, instance) = {
            let guard = state.workspace.lock().map_err(|_| Error::Unavailable)?;
            let workspace = guard.as_ref().ok_or(Error::Unavailable)?;
            let identity = workspace
                .adopted_identity
                .as_ref()
                .ok_or(Error::Unavailable)?
                .clone();
            if workspace.path != identity.canonical_path() {
                return Err(Error::Conflict);
            }
            (
                identity,
                workspace.metadata.root_path(),
                workspace.workflow_observations.instance_id(),
            )
        };
        let scope = WorkspaceScope::capture(&identity, &metadata_root)?;
        let capture = Self {
            identity,
            metadata_root,
            instance,
            scope,
        };
        capture.check_same_owner(state)?;
        Ok(capture)
    }

    pub(super) fn scope(&self) -> &WorkspaceScope {
        &self.scope
    }

    pub(super) fn check_same_owner(&self, state: &AppState) -> Result<(), Error> {
        let guard = state.workspace.lock().map_err(|_| Error::Unavailable)?;
        let workspace = guard.as_ref().ok_or(Error::Conflict)?;
        if workspace.workflow_observations.instance_id() != self.instance
            || workspace.path != self.identity.canonical_path()
            || workspace.metadata.root_path() != self.metadata_root
            || !workspace
                .adopted_identity
                .as_ref()
                .is_some_and(|identity| Arc::ptr_eq(identity, &self.identity))
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub(super) fn revalidate(&self, state: &AppState) -> Result<(), Error> {
        self.check_same_owner(state)?;
        // No filesystem calls under the application workspace lock.
        if WorkspaceScope::capture(&self.identity, &self.metadata_root)? != self.scope {
            return Err(Error::Conflict);
        }
        self.check_same_owner(state)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PeonCaptureError {
    ProxyUnqualified,
    ChangedRouteOrScope,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolvedCliExecutable {
    invocation_path: PathBuf,
    canonical_path: PathBuf,
}

fn resolve_cli_executable(command: &str) -> Result<ResolvedCliExecutable, Error> {
    if command.trim().is_empty() || command.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let candidate = Path::new(command);
    let invocation_path = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        let mut components = candidate.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => {
                crate::harness::detect::probe_installed_tool(command)
                    .ok_or(Error::Unavailable)?
                    .executable
            }
            // Reject ambient-CWD relative paths (e.g. `./tool`, `bin/tool`, or
            // Windows drive-relative `C:tool.exe`).
            _ => return Err(Error::Invalid),
        }
    };
    let canonical_path = invocation_path
        .canonicalize()
        .map_err(|_| Error::Unavailable)?;
    let meta = canonical_path.metadata().map_err(|_| Error::Unavailable)?;
    if !meta.is_file() {
        return Err(Error::Unavailable);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(Error::Unavailable);
        }
    }
    if invocation_path.to_str().is_none() || canonical_path.to_str().is_none() {
        return Err(Error::Invalid);
    }
    Ok(ResolvedCliExecutable {
        invocation_path,
        canonical_path,
    })
}

fn cli_transport_fingerprint(
    verified: bool,
    provider: &str,
    command: &str,
    resolved: &ResolvedCliExecutable,
    default_args: &[String],
    model_arg_template: Option<&str>,
    supports_model: bool,
    prompt_transport: &PromptTransport,
    explicit_model: Option<&str>,
    reasoning_effort: Option<&str>,
    reasoning_effort_args: &[String],
) -> Result<String, Error> {
    let invocation_text = resolved.invocation_path.to_str().ok_or(Error::Invalid)?;
    let resolved_text = resolved.canonical_path.to_str().ok_or(Error::Invalid)?;
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Record<'a> {
        version: &'static str,
        provider: &'a str,
        command: &'a str,
        invocation_path: &'a str,
        resolved_executable: &'a str,
        default_args: &'a [String],
        model_arg_template: Option<&'a str>,
        supports_model: bool,
        prompt_transport: &'a PromptTransport,
        explicit_model: Option<&'a str>,
        reasoning_effort: Option<&'a str>,
        reasoning_effort_args: &'a [String],
    }
    let bytes = serde_json::to_vec(&Record {
        version: if verified {
            "peon-verified-cli-v1"
        } else {
            "peon-cli-v1"
        },
        provider,
        command,
        invocation_path: invocation_text,
        resolved_executable: if verified {
            super::codex_policy::product(provider)
        } else {
            resolved_text
        },
        default_args,
        model_arg_template,
        supports_model,
        prompt_transport,
        explicit_model,
        reasoning_effort,
        reasoning_effort_args,
    })
    .map_err(|_| Error::Invalid)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) struct PreparedPeonCliRoute {
    command: String,
    resolved: ResolvedCliExecutable,
    transport_fingerprint: String,
    verified_fingerprint: String,
}

impl PreparedPeonCliRoute {
    fn prepare(selection: &PeonPrivacySelection) -> Result<Self, Error> {
        let PeonPrivacyTransport::Cli {
            command,
            default_args,
            model_arg_template,
            supports_model,
            prompt_transport,
            reasoning_effort,
            reasoning_effort_args,
        } = &selection.transport
        else {
            return Err(Error::Invalid);
        };
        let resolved = resolve_cli_executable(command)?;
        let fingerprint = |verified| {
            cli_transport_fingerprint(
                verified,
                &selection.provider,
                command,
                &resolved,
                default_args,
                model_arg_template.as_deref(),
                *supports_model,
                prompt_transport,
                selection.explicit_model.as_deref(),
                reasoning_effort.as_deref(),
                reasoning_effort_args,
            )
        };
        let transport_fingerprint = fingerprint(false)?;
        let verified_fingerprint = fingerprint(true)?;
        Ok(Self {
            command: command.clone(),
            resolved,
            transport_fingerprint,
            verified_fingerprint,
        })
    }

    /// Executable path formatted for `std::process::Command::new`: preserves
    /// the resolved `invocation_path` so both native symlinked dispatchers
    /// (e.g. `mise`) and shebang script shims (`#!/bin/sh`, `#!/usr/bin/env node`)
    /// receive the configured shim name in `argv[0]`/`$0`, while stripping any
    /// safe Windows `\\?\` verbatim prefix. `check_current()` and the
    /// `peon-cli-v1` fingerprint remain bound to both `invocation_path` and
    /// `canonical_path`.
    pub(super) fn launch_executable(&self) -> PathBuf {
        #[cfg(windows)]
        if let Some(raw) = self.resolved.invocation_path.to_str() {
            return PathBuf::from(crate::image_context::windows_launch_program_path(raw));
        }
        self.resolved.invocation_path.clone()
    }

    fn transport_fingerprint(&self) -> &str {
        &self.transport_fingerprint
    }

    fn check_current(&self) -> Result<(), Error> {
        let current = resolve_cli_executable(&self.command)?;
        if current != self.resolved {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

pub(super) enum PreparedPeonTransport {
    Ollama(QualifiedRoute),
    Cli(PreparedPeonCliRoute),
}

/// Captures the exact adopted workspace and qualified Peon route (direct Ollama
/// HTTP or resolved CLI executable). Live Peon admission revalidates under
/// live owner fences and executes through the qualified transport owner.
pub(crate) struct PreparedPeonRoute {
    pub(super) policy: super::codex_policy::Policy,
    workspace: AdoptedWorkspace,
    selection: PeonPrivacySelection,
    transport: PreparedPeonTransport,
}

/// Resolve actual Peon authority and run a short local capture decision under
/// the exact grant. The callback must not wait on application state owners.
pub(crate) fn with_peon_capture_grant<T>(
    state: &AppState,
    expected: Option<Revision>,
    operation: impl FnOnce(u64, Revision, &PeonPrivacySelection) -> T,
) -> Result<T, Error> {
    let store = state
        .providers
        .privacy_authority()
        .ok_or(Error::Unavailable)?;
    let mut route = PreparedPeonRoute::capture(state)?;
    let binding = route.saved_binding(state, &store)?;
    let grant = route
        .policy
        .capture(&store, &binding)?
        .ok_or(Error::Unavailable)?;
    if expected.is_some_and(|e| e != grant) {
        return Err(Error::Conflict);
    }
    route.revalidate(state)?;
    route.with_selection(state, || {
        route
            .policy
            .admit(&store, &binding, grant, false, || {
                if expected.is_none() {
                    store.attach_capture_owner(&state.peon.evaluation_capture)?;
                }
                let result = operation(route.workspace_instance(), grant, route.selection());
                // A failed same-store revoke can set global denial while
                // this admitted reservation still owns the storage lock. If its
                // invalidation ran before reservation created the slot, clear the
                // newly reserved slot before acknowledging it. Later denial
                // sees the already-registered owner and revokes directly.
                if expected.is_none() && store.locally_denied() {
                    let _ = state.peon.evaluation_capture.revoke_all();
                    return Err(Error::Unavailable);
                }
                Ok(result)
            })?
            .ok_or(Error::Conflict)?
    })
}

impl PreparedPeonRoute {
    fn prepare_transport(selection: &PeonPrivacySelection) -> Result<PreparedPeonTransport, Error> {
        match &selection.transport {
            PeonPrivacyTransport::Ollama { origin } => Ok(PreparedPeonTransport::Ollama(
                QualifiedRoute::prepare(origin).map_err(route_error)?,
            )),
            PeonPrivacyTransport::Cli { .. } => Ok(PreparedPeonTransport::Cli(
                PreparedPeonCliRoute::prepare(selection)?,
            )),
        }
    }

    pub(crate) fn capture(state: &AppState) -> Result<Self, Error> {
        let workspace = AdoptedWorkspace::capture(state)?;
        let selection = state.providers.privacy_peon_selection()?;
        if !safe_text(&selection.provider, 256) || !safe_text(&selection.model, 512) {
            return Err(Error::Invalid);
        }
        let transport = Self::prepare_transport(&selection)?;
        let prepared = Self {
            policy: Default::default(),
            workspace,
            selection,
            transport,
        };
        prepared.revalidate(state)?;
        Ok(prepared)
    }

    pub(super) fn capture_for_dispatch(state: &AppState) -> Result<Self, PeonCaptureError> {
        let workspace = AdoptedWorkspace::capture(state).map_err(|err| match err {
            Error::Conflict | Error::Invalid => PeonCaptureError::ChangedRouteOrScope,
            _ => PeonCaptureError::Unavailable,
        })?;
        let selection = state
            .providers
            .privacy_peon_selection()
            .map_err(|_| PeonCaptureError::ChangedRouteOrScope)?;
        if !safe_text(&selection.provider, 256) || !safe_text(&selection.model, 512) {
            return Err(PeonCaptureError::ChangedRouteOrScope);
        }
        let transport =
            match &selection.transport {
                PeonPrivacyTransport::Ollama { origin } => PreparedPeonTransport::Ollama(
                    QualifiedRoute::prepare(origin).map_err(|err| match err {
                        RouteError::ProxyUnqualified => PeonCaptureError::ProxyUnqualified,
                        RouteError::InvalidEndpoint => PeonCaptureError::ChangedRouteOrScope,
                        RouteError::Unavailable => PeonCaptureError::Unavailable,
                    })?,
                ),
                PeonPrivacyTransport::Cli { .. } => PreparedPeonTransport::Cli(
                    PreparedPeonCliRoute::prepare(&selection)
                        .map_err(|_| PeonCaptureError::ChangedRouteOrScope)?,
                ),
            };
        let prepared = Self {
            policy: Default::default(),
            workspace,
            selection,
            transport,
        };
        prepared.revalidate(state).map_err(|err| match err {
            Error::Conflict | Error::Invalid => PeonCaptureError::ChangedRouteOrScope,
            _ => PeonCaptureError::Unavailable,
        })?;
        Ok(prepared)
    }

    pub(crate) fn revalidate(&self, state: &AppState) -> Result<(), Error> {
        self.policy.current()?;
        if self.policy.verified() && !self.eligible(state) {
            return Err(Error::Conflict);
        }
        self.workspace.revalidate(state)?;
        if state.providers.privacy_peon_selection()? != self.selection {
            return Err(Error::Conflict);
        }
        self.check_route_current()?;
        self.workspace.check_same_owner(state)
    }

    pub(super) fn workspace_instance(&self) -> u64 {
        self.workspace.instance
    }

    pub(crate) fn workspace_scope(&self) -> &WorkspaceScope {
        &self.workspace.scope
    }

    pub(crate) fn provider(&self) -> &str {
        &self.selection.provider
    }

    pub(crate) fn model(&self) -> &str {
        &self.selection.model
    }

    pub(crate) fn endpoint(&self) -> Option<&str> {
        match &self.transport {
            PreparedPeonTransport::Ollama(route) => Some(route.origin()),
            PreparedPeonTransport::Cli(_) => None,
        }
    }

    pub(crate) fn execution(&self) -> Execution {
        match &self.transport {
            PreparedPeonTransport::Ollama(route) => route.execution(),
            PreparedPeonTransport::Cli(_) => Execution::Unknown,
        }
    }

    pub(crate) fn transport_fingerprint(&self) -> &str {
        match &self.transport {
            PreparedPeonTransport::Ollama(route) => route.transport_fingerprint(),
            PreparedPeonTransport::Cli(route) => route.transport_fingerprint(),
        }
    }

    fn eligible(&self, state: &AppState) -> bool {
        let PreparedPeonTransport::Cli(cli) = &self.transport else {
            return false;
        };
        super::codex_policy::eligible(
            state,
            self.provider(),
            &cli.command,
            &cli.resolved.invocation_path,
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
        let PreparedPeonTransport::Cli(cli) = &self.transport else {
            return Err(Error::Invalid);
        };
        self.policy.load(
            store,
            &cli.resolved.invocation_path,
            &cli.resolved.canonical_path,
        )
    }

    pub(super) fn inspect_updates(
        &mut self,
        state: &AppState,
        store: &super::Store,
    ) -> Result<bool, Error> {
        if !self.eligible(state) {
            return Err(Error::Conflict);
        }
        store.verified_status(&self.binding()?, || {
            self.verify_updates(state, store)?;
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
            workspace: self.workspace.scope.clone(),
            purpose: Purpose::Peon,
            provider: self.selection.provider.clone(),
            transport_fingerprint: self.transport_fingerprint().into(),
            model: self.selection.model.clone(),
            endpoint: self.endpoint().map(str::to_owned),
            execution: self.execution(),
            context: Context::PeonTerminal,
            exclusions: Vec::new(),
            disclosure_version: PEON_DISCLOSURE_VERSION,
        };
        if self.policy.verified() {
            let PreparedPeonTransport::Cli(cli) = &self.transport else {
                return Err(Error::Invalid);
            };
            binding.disclosure_version = 2;
            binding.transport_fingerprint = cli.verified_fingerprint.clone();
        }
        if !binding.valid() {
            return Err(Error::Invalid);
        }
        Ok(binding)
    }

    // Keep the catalog stable through the provider and grant checks. An
    // override need not change the resolved command or invocation arguments.
    pub(super) fn with_selection<T>(
        &self,
        state: &AppState,
        operation: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        let run = || {
            state
                .providers
                .with_peon_privacy_selection_locked(self.selection(), operation)
        };
        if !self.policy.verified() {
            return run();
        }
        state
            .harness_store
            .with_locked_snapshot(|s| {
                if !super::codex_policy::stock(&s, self.provider()) {
                    return Err(Error::Conflict);
                }
                run()
            })
            .map_err(|_| Error::Unavailable)?
    }

    pub(super) fn selection(&self) -> &PeonPrivacySelection {
        &self.selection
    }

    pub(super) fn transport(&self) -> &PreparedPeonTransport {
        &self.transport
    }

    pub(super) fn check_workspace_owner(&self, state: &AppState) -> Result<(), Error> {
        self.workspace.check_same_owner(state)
    }

    pub(super) fn check_route_current(&self) -> Result<(), Error> {
        self.policy.current()?;
        match &self.transport {
            PreparedPeonTransport::Ollama(route) => route.check_current().map_err(route_error),
            PreparedPeonTransport::Cli(route) => route.check_current(),
        }
    }

    /// Fast in-memory policy check safe to invoke while holding provider locks.
    /// CLI executable/PATH checks run outside provider locks in `revalidate()`
    /// and immediately before `with_peon_privacy_selection_locked`.
    fn check_in_memory_route_policy(&self) -> Result<(), Error> {
        match &self.transport {
            PreparedPeonTransport::Ollama(route) => route.check_current().map_err(route_error),
            PreparedPeonTransport::Cli(_) => Ok(()),
        }
    }
}

pub(super) fn route_error(error: RouteError) -> Error {
    match error {
        RouteError::InvalidEndpoint => Error::Invalid,
        RouteError::ProxyUnqualified | RouteError::Unavailable => Error::Unavailable,
    }
}

/// Version 1 fixes the code-owned outgoing text and derived-reference limits.
/// Broader content semantics require a new version and acknowledgement.
const PEON_DISCLOSURE_VERSION: u32 = 1;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DerivedPrReferenceSource {
    output_and_final_scan: &'static str,
    title: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeonDisclosureContextLimits {
    output_prefix_max_scalars: usize,
    title_instruction_prefix_max_scalars: usize,
    title_recent_output_suffix_max_scalars: usize,
    derived_pr_reference_max_count: usize,
    derived_pr_reference_max_digits: usize,
    derived_pr_reference_source: DerivedPrReferenceSource,
    title_includes_contextual_refinement_flag: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeonDisclosureView<'a> {
    state: &'static str,
    dispatch_integration: &'static str,
    workspace: &'a str,
    purpose: Purpose,
    provider: &'a str,
    model: &'a str,
    endpoint: Option<&'a str>,
    execution: Execution,
    automatic: bool,
    context: Context,
    disclosure_version: u32,
    terminal_may_contain_private_content: bool,
    context_limits: PeonDisclosureContextLimits,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeonReviewChallengeView<'a> {
    #[serde(flatten)]
    disclosure: PeonDisclosureView<'a>,
    expected_revision: Option<Revision>,
    review_token: PeonReviewToken,
}

fn disclosure_view<'a>(
    route: &'a PreparedPeonRoute,
    state_label: &'static str,
) -> PeonDisclosureView<'a> {
    PeonDisclosureView {
        state: state_label,
        dispatch_integration: "active",
        workspace: route.workspace_scope().canonical_path(),
        purpose: Purpose::Peon,
        provider: route.provider(),
        model: route.model(),
        endpoint: route.endpoint(),
        execution: route.execution(),
        automatic: true,
        context: Context::PeonTerminal,
        disclosure_version: PEON_DISCLOSURE_VERSION,
        terminal_may_contain_private_content: true,
        context_limits: PeonDisclosureContextLimits {
            output_prefix_max_scalars: crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            title_instruction_prefix_max_scalars: crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            title_recent_output_suffix_max_scalars: crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            derived_pr_reference_max_count: crate::peon::PR_REFERENCE_MAX_COUNT,
            derived_pr_reference_max_digits: crate::peon::PR_REFERENCE_MAX_DIGITS,
            derived_pr_reference_source: DerivedPrReferenceSource {
                output_and_final_scan: "full-available-terminal-output",
                title: "full-user-instruction",
            },
            title_includes_contextual_refinement_flag: true,
        },
    }
}

/// Read-only desktop preview. No stored grant or approval token is constructed.
pub(crate) fn preview_peon(state: &AppState) -> Result<serde_json::Value, Error> {
    let mut route = PreparedPeonRoute::capture(state)?;
    if let Some(endpoint) = route.endpoint() {
        if !safe_text(endpoint, 2048) {
            return Err(Error::Invalid);
        }
    }
    let mut preview = serde_json::to_value(disclosure_view(&route, "preview-only"))
        .map_err(|_| Error::Invalid)?;
    let store = state.providers.privacy_authority();
    let (status, policy) =
        super::codex_policy::preview(store.as_deref(), &route.binding()?, |store| {
            route.inspect_updates(state, store)
        });
    preview["authorization"] = status.into();
    if let Some(policy) = policy {
        preview[if route.provider() == "claude-code" {
            "claudePolicy"
        } else {
            "codexPolicy"
        }] = policy.into();
    }
    route.revalidate(state)?;
    Ok(preview)
}

/// Prepare a single-use, memory-only Peon reviewed-disclosure challenge bound
/// to the current adopted workspace, qualified Ollama route, and authority
/// document revision. Does not create a grant or activate live dispatch.
pub(crate) fn prepare_peon_review(state: &AppState) -> Result<serde_json::Value, Error> {
    review_peon_policy(state, None)
}

pub(crate) fn review_peon_policy(
    state: &AppState,
    updates: Option<&str>,
) -> Result<serde_json::Value, Error> {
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
    let mut route = PreparedPeonRoute::capture(state)?;
    if let Some(provider) = updates {
        if route.provider() != provider {
            return Err(Error::Conflict);
        }
        route.verify_updates(state, &store)?;
    }
    let binding = route.binding()?;
    let token = PeonReviewToken::generate()?;
    let mut view = serde_json::to_value(PeonReviewChallengeView {
        disclosure: disclosure_view(&route, "review-ready"),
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
    route.revalidate(state)?;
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
    store.insert_pending_peon_review(
        token,
        Instant::now(),
        PendingPeonReview {
            expected_revision: snapshot.revision,
            route,
            binding,
        },
    )?;
    Ok(view)
}

/// Consume a single-use Peon reviewed-disclosure challenge and atomically write
/// the Peon grant under the workspace-adoption fence (`projection_lock`), live
/// provider mutation owners (`operation_state` then `settings`), and innermost
/// store owner. Live Peon dispatch remains unintegrated.
pub(crate) fn approve_peon_review(
    state: &AppState,
    expected_revision: Option<Revision>,
    review_token: PeonReviewToken,
) -> Result<Snapshot, Error> {
    let store = state
        .providers
        .privacy_authority()
        .ok_or(Error::Unavailable)?;
    if store.locally_denied() {
        store.clear_pending_peon_reviews();
        return Err(Error::Unavailable);
    }
    let mut pending = store
        .take_pending_peon_review(review_token, Instant::now())?
        .ok_or(Error::Conflict)?;
    if pending.expected_revision != expected_revision {
        return Err(Error::Conflict);
    }
    // Revalidate workspace/selection/executable outside `projection_lock` and
    // provider locks so filesystem/PATH checks never block other operations.
    if pending.route.policy.needs_recheck() {
        pending.route.verify_updates(state, &store)?;
    }
    pending.route.revalidate(state)?;
    // Hold the workspace-adoption fence across owner revalidation and the
    // authority commit so a concurrent workspace switch/reopen cannot retire
    // the reviewed workspace instance before `store.approve` publishes.
    let _projection = state
        .lock_projection_fence_result(crate::input_fence_metrics::FenceHolder::Other)
        .map_err(|_| Error::Unavailable)?;
    pending.route.check_workspace_owner(state)?;
    let binding = pending.binding;
    pending.route.with_selection(state, || {
        pending.route.check_in_memory_route_policy()?;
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
}
