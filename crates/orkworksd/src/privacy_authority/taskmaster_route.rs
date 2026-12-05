//! Source-only Taskmaster Ollama workspace/route/context candidate. Not a grant,
//! disclosure approval or atomic live admission lease.
use super::{
    ollama_route::QualifiedRoute,
    peon_route::{route_error, AdoptedWorkspace},
    safe_text, Context, Error, Execution, Purpose, WorkspaceScope,
};
use crate::{
    providers::native_inference::NativeProfile,
    taskmaster::{
        provider_catalog::NativeRevision,
        runtime::{ContextLevel, TaskmasterRuntime, TaskmasterSelection, TaskmasterSettings},
    },
    AppState,
};
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
struct EffectiveRoute {
    runtime_root: PathBuf,
    generation: u64,
    settings: TaskmasterSettings,
    selection: TaskmasterSelection,
    native: NativeRevision,
}

impl EffectiveRoute {
    fn capture(
        state: &AppState,
        runtime: &TaskmasterRuntime,
        workspace: &Path,
        purpose: Purpose,
    ) -> Result<Self, Error> {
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
        Ok(Self {
            runtime_root: runtime.root_path().to_path_buf(),
            generation: snapshot.generation,
            settings: snapshot.settings,
            selection,
            native,
        })
    }
}

pub(crate) struct PreparedTaskmasterRoute {
    workspace: AdoptedWorkspace,
    purpose: Purpose,
    effective: EffectiveRoute,
    route: QualifiedRoute,
}

impl PreparedTaskmasterRoute {
    /// The caller supplies its existing Taskmaster runtime owner, never a
    /// renderer path or settings object. A missing explicit origin is blocked.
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
        let origin = effective
            .selection
            .ollama_base_url
            .as_deref()
            .ok_or(Error::Unavailable)?;
        let route = QualifiedRoute::prepare(origin).map_err(route_error)?;
        let prepared = Self {
            workspace,
            purpose,
            effective,
            route,
        };
        prepared.revalidate(state, runtime)?;
        Ok(prepared)
    }

    pub(crate) fn revalidate(
        &self,
        state: &AppState,
        runtime: &TaskmasterRuntime,
    ) -> Result<(), Error> {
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
        self.route.check_current().map_err(route_error)?;
        self.workspace.check_same_owner(state)
    }

    pub(crate) fn purpose(&self) -> Purpose {
        self.purpose
    }
    pub(crate) fn workspace_scope(&self) -> &WorkspaceScope {
        self.workspace.scope()
    }
    pub(crate) fn model(&self) -> &str {
        &self.effective.selection.model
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
    pub(crate) fn context(&self) -> Context {
        match self.effective.settings.context_level {
            ContextLevel::SessionObservations => Context::SessionObservations,
            ContextLevel::WorkflowContext => Context::Workflow,
            ContextLevel::SourceCode => Context::SourceCode,
        }
    }
    pub(crate) fn exclusions(&self) -> &[String] {
        &self.effective.settings.excluded_paths
    }
}
