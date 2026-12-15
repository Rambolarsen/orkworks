use crate::harness::definition::LaunchCapability;
use crate::harness::store::{HarnessDocumentRevision, HarnessSnapshot};
use crate::metadata::WorkspaceMemory;
use crate::workspace_runtime::WorkspaceIdentity;
use crate::AppState;
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use std::sync::Arc;

static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn tool_enabled_with_command(
    store: &HarnessSnapshot,
    memory: &WorkspaceMemory,
    id: &str,
    expected_command: &str,
) -> bool {
    if !memory.active_harness_ids.iter().any(|active| active == id) {
        return false;
    }
    let Some(tool) = store.registry.get(id) else {
        return false;
    };
    matches!(
        &tool.definition.launch,
        LaunchCapability::CommandTemplate { command, .. } if command == expected_command
    )
}

struct Scope {
    workspace: Arc<WorkspaceIdentity>,
    active_revision: u64,
    config_revision: Option<HarnessDocumentRevision>,
    codex_enabled: bool,
    antigravity_enabled: bool,
    copilot_enabled: bool,
}

impl Scope {
    fn current(state: &AppState) -> Option<Self> {
        let store = state.harness_store.snapshot().ok()?;
        let guard = state.workspace.lock().ok()?;
        let workspace = guard.as_ref()?;
        let memory = workspace.metadata.read_workspace_memory()?;
        let codex_enabled = tool_enabled_with_command(&store, &memory, "codex", "codex");
        let antigravity_enabled = tool_enabled_with_command(&store, &memory, "antigravity", "agy");
        let copilot_enabled = tool_enabled_with_command(&store, &memory, "copilot", "copilot");
        if !codex_enabled && !antigravity_enabled && !copilot_enabled {
            return None;
        }
        Some(Self {
            workspace: workspace.adopted_identity.clone()?,
            active_revision: memory.active_harness_revision,
            config_revision: store.document_revision,
            codex_enabled,
            antigravity_enabled,
            copilot_enabled,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.workspace, &other.workspace)
            && self.active_revision == other.active_revision
            && self.config_revision == other.config_revision
            && self.codex_enabled == other.codex_enabled
            && self.antigravity_enabled == other.antigravity_enabled
            && self.copilot_enabled == other.copilot_enabled
    }
}

pub(crate) async fn refresh(State(state): State<Arc<AppState>>) -> Result<Json<Value>, StatusCode> {
    let Some(scope) = Scope::current(&state) else {
        return Ok(Json(
            json!({"codex": null, "antigravity": null, "copilot": null}),
        ));
    };
    let _refresh = REFRESH
        .try_lock()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let (codex_windows, antigravity_windows, copilot_windows) = tokio::join!(
        async {
            if scope.codex_enabled {
                crate::runtime::codex_native::read_installed_allowance().await
            } else {
                None
            }
        },
        async {
            if scope.antigravity_enabled {
                crate::runtime::quota::read_antigravity_allowance().await
            } else {
                None
            }
        },
        async {
            if scope.copilot_enabled {
                crate::runtime::copilot_quota::read_copilot_allowance().await
            } else {
                None
            }
        },
    );
    if !Scope::current(&state).is_some_and(|current| scope.matches(&current)) {
        return Err(StatusCode::CONFLICT);
    }
    let observed_at = chrono::Utc::now().to_rfc3339();
    Ok(Json(json!({
        "codex": codex_windows.map(|windows| json!({"observedAt": observed_at, "windows": windows})),
        "antigravity": antigravity_windows.map(|windows| json!({"observedAt": observed_at, "windows": windows})),
        "copilot": copilot_windows.map(|windows| json!({"observedAt": observed_at, "windows": windows})),
    })))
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
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
    };
    let mut current = Scope {
        workspace,
        active_revision: 1,
        config_revision: None,
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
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
    current.antigravity_enabled = false;
    assert!(!initial.matches(&current));
    current.antigravity_enabled = true;
    current.codex_enabled = false;
    assert!(!initial.matches(&current));
    current.codex_enabled = true;
    current.copilot_enabled = false;
    assert!(!initial.matches(&current));
    current.copilot_enabled = true;
    current.workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
    assert!(!initial.matches(&current));
}
