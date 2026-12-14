use crate::AppState;
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) async fn refresh(
    State(_state): State<Arc<AppState>>,
) -> Result<Json<Value>, StatusCode> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        return macos::refresh(&_state).await;
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    Ok(Json(json!({"codex": null})))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod macos {
    use super::*;
    use crate::harness::definition::LaunchCapability;
    use crate::harness::store::HarnessDocumentRevision;
    use crate::workspace_runtime::WorkspaceIdentity;

    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct Scope {
        workspace: Arc<WorkspaceIdentity>,
        active_revision: u64,
        config_revision: Option<HarnessDocumentRevision>,
    }

    impl Scope {
        fn current(state: &AppState) -> Option<Self> {
            let store = state.harness_store.snapshot().ok()?;
            let tool = store.registry.get("codex")?;
            if !matches!(
                &tool.definition.launch,
                LaunchCapability::CommandTemplate {command, args, model_prefix: None}
                    if command == "codex" && args == &["--model", "{model}"]
            ) {
                return None;
            }
            let guard = state.workspace.lock().ok()?;
            let workspace = guard.as_ref()?;
            let memory = workspace.metadata.read_workspace_memory()?;
            if !memory.active_harness_ids.iter().any(|id| id == "codex") {
                return None;
            }
            Some(Self {
                workspace: workspace.adopted_identity.clone()?,
                active_revision: memory.active_harness_revision,
                config_revision: store.document_revision,
            })
        }

        fn matches(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.workspace, &other.workspace)
                && self.active_revision == other.active_revision
                && self.config_revision == other.config_revision
        }
    }

    #[cfg(test)]
    #[test]
    fn allowance_scope_rejects_replacement_workspace_and_changed_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
        let initial = Scope {
            workspace: workspace.clone(),
            active_revision: 1,
            config_revision: None,
        };
        let mut current = Scope {
            workspace,
            active_revision: 1,
            config_revision: None,
        };
        assert!(initial.matches(&current));
        current.active_revision += 1;
        assert!(!initial.matches(&current));
        current.active_revision = 1;
        current.config_revision = Some(
            serde_json::from_value(json!(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            ))
            .unwrap(),
        );
        assert!(!initial.matches(&current));
        current.config_revision = None;
        current.workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
        assert!(!initial.matches(&current));
    }

    pub(super) async fn refresh(state: &AppState) -> Result<Json<Value>, StatusCode> {
        let Some(scope) = Scope::current(state) else {
            return Ok(Json(json!({"codex": null})));
        };
        let _refresh = REFRESH
            .try_lock()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let Some(windows) = crate::runtime::codex_native::read_installed_allowance().await else {
            return Ok(Json(json!({"codex": null})));
        };
        if !Scope::current(state).is_some_and(|current| scope.matches(&current)) {
            return Err(StatusCode::CONFLICT);
        }
        Ok(Json(json!({
            "codex": {"observedAt": chrono::Utc::now().to_rfc3339(), "windows": windows}
        })))
    }
}
