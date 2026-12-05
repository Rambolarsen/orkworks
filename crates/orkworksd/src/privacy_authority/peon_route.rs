//! Source-only join of the actual adopted workspace and current applied Peon
//! Ollama model/transport. Neither a complete disclosure binding nor a grant.
use super::{
    ollama_route::{QualifiedRoute, RouteError},
    safe_text, Error, Execution, WorkspaceScope,
};
use crate::{providers::PeonPrivacySelection, workspace_runtime::WorkspaceIdentity, AppState};
use std::{path::PathBuf, sync::Arc};

struct AdoptedWorkspace {
    identity: Arc<WorkspaceIdentity>,
    metadata_root: PathBuf,
    instance: u64,
    scope: WorkspaceScope,
}

impl AdoptedWorkspace {
    fn capture(state: &AppState) -> Result<Self, Error> {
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

    fn check_same_owner(&self, state: &AppState) -> Result<(), Error> {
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

    fn revalidate(&self, state: &AppState) -> Result<(), Error> {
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

fn route_error(error: RouteError) -> Error {
    match error {
        RouteError::InvalidEndpoint => Error::Invalid,
        RouteError::ProxyUnqualified | RouteError::Unavailable => Error::Unavailable,
    }
}
