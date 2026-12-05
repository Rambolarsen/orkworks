use super::{taskmaster_route::PreparedTaskmasterRoute, Context, Error, Execution, Purpose};
use crate::{
    taskmaster::runtime::{
        ContextLevel, SelectionOverride, TaskmasterRuntime, TaskmasterSelection,
        TaskmasterSettings, WorkspaceOverride,
    },
    workspace_runtime::WorkspaceIdentity,
};

#[test]
#[ignore = "child only: synthetic workspace and proxy-free no-send qualification"]
fn taskmaster_route_child() {
    assert_eq!(
        std::env::var("ORKWORKS_TASKMASTER_ROUTE_TEST").as_deref(),
        Ok("1")
    );
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    let root = temp.path().join("runtime");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&root).unwrap();
    let state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = std::sync::Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
    }
    let runtime = TaskmasterRuntime::open(root);
    let selection = TaskmasterSelection {
        provider: "ollama".into(),
        model: "global-model".into(),
        reasoning_effort: None,
        ollama_base_url: Some("http://127.0.0.1:11434".into()),
    };
    let mut settings = TaskmasterSettings {
        enabled: false,
        selection: Some(selection.clone()),
        ..Default::default()
    };
    let workspace_key = canonical.to_str().unwrap().to_owned();
    let override_selection = TaskmasterSelection {
        model: "workspace-model".into(),
        ollama_base_url: Some("http://127.0.0.1:11435".into()),
        ..selection.clone()
    };
    settings.workspace_overrides.insert(
        workspace_key.clone(),
        WorkspaceOverride {
            selection: SelectionOverride::Set(override_selection),
            context_level: Some(ContextLevel::SourceCode),
            excluded_paths: Some(vec!["private.md".into()]),
            ..Default::default()
        },
    );
    runtime.replace_settings(settings.clone()).unwrap();
    let manual =
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).unwrap();
    assert_eq!(manual.purpose(), Purpose::TaskmasterManual);
    assert_eq!(manual.workspace_scope().canonical_path(), workspace_key);
    assert_eq!(manual.model(), "workspace-model");
    assert_eq!(manual.endpoint(), "http://127.0.0.1:11435");
    assert_eq!(manual.execution(), Execution::Unknown);
    assert_eq!(manual.context(), Context::SourceCode);
    assert_eq!(manual.exclusions(), &["private.md".to_string()]);
    assert_eq!(manual.revalidate(&state, &runtime), Ok(()));
    assert!(
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterBackground).is_err()
    );
    assert!(PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::Peon).is_err());
    // The native catalog revision can change without a Taskmaster setting write.
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            document.overrides.entry("codex".into()).or_default().name = Some("Changed".into());
            Ok(())
        })
        .unwrap();
    assert_eq!(manual.revalidate(&state, &runtime), Err(Error::Conflict));
    let manual =
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).unwrap();
    assert_eq!(manual.revalidate(&state, &runtime), Ok(()));
    settings.enabled = true;
    runtime.replace_settings(settings.clone()).unwrap();
    assert!(manual.revalidate(&state, &runtime).is_err());
    let background =
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterBackground).unwrap();
    assert_eq!(background.purpose(), Purpose::TaskmasterBackground);
    assert_eq!(background.revalidate(&state, &runtime), Ok(()));
    settings
        .workspace_overrides
        .get_mut(&workspace_key)
        .unwrap()
        .excluded_paths = Some(vec!["other.md".into()]);
    runtime.replace_settings(settings.clone()).unwrap();
    assert_eq!(
        background.revalidate(&state, &runtime),
        Err(Error::Conflict)
    );
    let fresh =
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).unwrap();
    // Same path, a new retained adoption object is not the same live owner.
    state
        .workspace
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .adopted_identity = Some(std::sync::Arc::new(
        WorkspaceIdentity::resolve(&workspace).unwrap(),
    ));
    assert_eq!(fresh.revalidate(&state, &runtime), Err(Error::Conflict));
    settings
        .workspace_overrides
        .get_mut(&workspace_key)
        .unwrap()
        .selection = SelectionOverride::Clear;
    runtime.replace_settings(settings.clone()).unwrap();
    assert!(PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).is_err());
    settings.workspace_overrides.clear();
    settings.selection.as_mut().unwrap().ollama_base_url = None;
    runtime.replace_settings(settings.clone()).unwrap();
    assert!(PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).is_err());
}

#[test]
fn taskmaster_ollama_route_keeps_purpose_workspace_and_effective_context() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "privacy_authority::taskmaster_route_tests::taskmaster_route_child",
        "--ignored",
    ]);
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        child.env_remove(key);
    }
    let result = child
        .env("ORKWORKS_TASKMASTER_ROUTE_TEST", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}
