//! Join of the actual adopted workspace and current applied Peon Ollama
//! model/transport, plus reviewed-disclosure consent challenges and atomic Peon
//! grant approval. Live Peon Ollama dispatch uses this owner via `peon_dispatch`.
use super::{
    ollama_route::{QualifiedRoute, RouteError},
    safe_text, Binding, Context, Error, Execution, Purpose, Revision, Snapshot, WorkspaceScope,
};
use crate::{providers::PeonPrivacySelection, workspace_runtime::WorkspaceIdentity, AppState};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::PathBuf,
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

/// Captures the exact adopted workspace and qualified Peon Ollama route.
/// Live Peon Ollama admission revalidates under live owner fences and
/// executes through the qualified private transport owner.
pub(crate) struct PreparedPeonRoute {
    workspace: AdoptedWorkspace,
    selection: PeonPrivacySelection,
    route: QualifiedRoute,
}

impl PreparedPeonRoute {
    pub(crate) fn capture(state: &AppState) -> Result<Self, Error> {
        let workspace = AdoptedWorkspace::capture(state)?;
        let selection = state.providers.privacy_peon_selection()?;
        if !safe_text(&selection.model, 512) {
            return Err(Error::Invalid);
        }
        let route = QualifiedRoute::prepare(&selection.origin).map_err(route_error)?;
        let prepared = Self {
            workspace,
            selection,
            route,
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
        if !safe_text(&selection.model, 512) {
            return Err(PeonCaptureError::ChangedRouteOrScope);
        }
        let route = QualifiedRoute::prepare(&selection.origin).map_err(|err| match err {
            RouteError::ProxyUnqualified => PeonCaptureError::ProxyUnqualified,
            RouteError::InvalidEndpoint => PeonCaptureError::ChangedRouteOrScope,
            RouteError::Unavailable => PeonCaptureError::Unavailable,
        })?;
        let prepared = Self {
            workspace,
            selection,
            route,
        };
        prepared.revalidate(state).map_err(|err| match err {
            Error::Conflict | Error::Invalid => PeonCaptureError::ChangedRouteOrScope,
            _ => PeonCaptureError::Unavailable,
        })?;
        Ok(prepared)
    }

    pub(crate) fn revalidate(&self, state: &AppState) -> Result<(), Error> {
        self.workspace.revalidate(state)?;
        if state.providers.privacy_peon_selection()? != self.selection {
            return Err(Error::Conflict);
        }
        self.route.check_current().map_err(route_error)?;
        self.workspace.check_same_owner(state)
    }

    pub(crate) fn workspace_scope(&self) -> &WorkspaceScope {
        &self.workspace.scope
    }

    pub(crate) fn model(&self) -> &str {
        &self.selection.model
    }

    pub(crate) fn endpoint(&self) -> &str {
        self.route.origin()
    }

    pub(crate) fn execution(&self) -> Execution {
        self.route.execution()
    }

    pub(crate) fn transport_fingerprint(&self) -> &str {
        self.route.transport_fingerprint()
    }

    pub(crate) fn binding(&self) -> Result<Binding, Error> {
        let binding = Binding {
            workspace: self.workspace.scope.clone(),
            purpose: Purpose::Peon,
            provider: "ollama".into(),
            transport_fingerprint: self.route.transport_fingerprint().into(),
            model: self.selection.model.clone(),
            endpoint: Some(self.route.origin().into()),
            execution: self.route.execution(),
            context: Context::PeonTerminal,
            exclusions: Vec::new(),
            disclosure_version: PEON_DISCLOSURE_VERSION,
        };
        if !binding.valid() {
            return Err(Error::Invalid);
        }
        Ok(binding)
    }

    pub(super) fn selection(&self) -> &PeonPrivacySelection {
        &self.selection
    }

    pub(super) fn route(&self) -> &QualifiedRoute {
        &self.route
    }

    pub(super) fn check_workspace_owner(&self, state: &AppState) -> Result<(), Error> {
        self.workspace.check_same_owner(state)
    }

    fn check_route_current(&self) -> Result<(), Error> {
        self.route.check_current().map_err(route_error)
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
    provider: &'static str,
    model: &'a str,
    endpoint: &'a str,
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
        dispatch_integration: "not-integrated",
        workspace: route.workspace_scope().canonical_path(),
        purpose: Purpose::Peon,
        provider: "ollama",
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
    let route = PreparedPeonRoute::capture(state)?;
    if !safe_text(route.endpoint(), 2048) {
        return Err(Error::Invalid);
    }
    let preview = serde_json::to_value(disclosure_view(&route, "preview-only"))
        .map_err(|_| Error::Invalid)?;
    route.revalidate(state)?;
    Ok(preview)
}

/// Prepare a single-use, memory-only Peon reviewed-disclosure challenge bound
/// to the current adopted workspace, qualified Ollama route, and authority
/// document revision. Does not create a grant or activate live dispatch.
pub(crate) fn prepare_peon_review(state: &AppState) -> Result<serde_json::Value, Error> {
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
    let route = PreparedPeonRoute::capture(state)?;
    let binding = route.binding()?;
    let token = PeonReviewToken::generate()?;
    let view = serde_json::to_value(PeonReviewChallengeView {
        disclosure: disclosure_view(&route, "review-ready"),
        expected_revision: snapshot.revision,
        review_token: token,
    })
    .map_err(|_| Error::Invalid)?;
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
    let pending = store
        .take_pending_peon_review(review_token, Instant::now())?
        .ok_or(Error::Conflict)?;
    if pending.expected_revision != expected_revision {
        return Err(Error::Conflict);
    }
    // Hold the workspace-adoption fence across owner revalidation and the
    // authority commit so a concurrent workspace switch/reopen cannot retire
    // the reviewed workspace instance before `store.approve` publishes.
    let _projection = state
        .projection_lock
        .lock()
        .map_err(|_| Error::Unavailable)?;
    pending.route.revalidate(state)?;
    let binding = pending.binding;
    state
        .providers
        .with_peon_privacy_selection_locked(pending.route.selection(), || {
            pending.route.check_route_current()?;
            match store.approve(expected_revision, binding.clone()) {
                Ok(snapshot) => Ok(snapshot),
                // `binding` was already validated at review capture time;
                // `Error::Invalid` here indicates corrupt on-disk authority
                // state requiring recovery rather than a bad request payload.
                Err(Error::Invalid) => Err(Error::Conflict),
                Err(error) => Err(error),
            }
        })
}
