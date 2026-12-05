//! Source-only join of the actual adopted workspace and current applied Peon
//! Ollama model/transport. Neither a complete disclosure binding nor a grant.
use super::{
    ollama_route::{QualifiedRoute, RouteError},
    safe_text, Error, Execution, WorkspaceScope,
};
use crate::{providers::PeonPrivacySelection, workspace_runtime::WorkspaceIdentity, AppState};
use std::{path::PathBuf, sync::Arc};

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

/// Captures the exact workspace and model/route, but not the final context
/// bounds or disclosure version. It cannot issue or satisfy a grant. Future
/// admission must revalidate under the existing live owner fences and execute
/// through the same qualified private transport owner.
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

/// Read-only desktop preview. No stored grant or reusable approval token is
/// constructed: the complete consent/admission owner is still outstanding.
pub(crate) fn preview_peon(state: &AppState) -> Result<serde_json::Value, Error> {
    let route = PreparedPeonRoute::capture(state)?;
    if !safe_text(route.endpoint(), 2048) {
        return Err(Error::Invalid);
    }
    let preview = serde_json::json!({
        "state": "preview-only",
        "dispatchIntegration": "not-integrated",
        "workspace": route.workspace_scope().canonical_path(),
        "purpose": super::Purpose::Peon,
        "provider": "ollama",
        "model": route.model(),
        "endpoint": route.endpoint(),
        "execution": route.execution(),
        "automatic": true,
        "context": super::Context::PeonTerminal,
        "disclosureVersion": PEON_DISCLOSURE_VERSION,
        "terminalMayContainPrivateContent": true,
        "contextLimits": {
            "outputPrefixMaxScalars": crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            "titleInstructionPrefixMaxScalars": crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            "titleRecentOutputSuffixMaxScalars": crate::peon::TEXT_EXCERPT_MAX_SCALARS,
            "derivedPrReferenceMaxCount": crate::peon::PR_REFERENCE_MAX_COUNT,
            "derivedPrReferenceMaxDigits": crate::peon::PR_REFERENCE_MAX_DIGITS,
            "derivedPrReferenceSource": {
                "outputAndFinalScan": "full-available-terminal-output",
                "title": "full-user-instruction",
            },
            "titleIncludesContextualRefinementFlag": true,
        },
    });
    route.revalidate(state)?;
    Ok(preview)
}
