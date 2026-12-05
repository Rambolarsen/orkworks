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

#[test]
#[ignore = "child only: synthetic workspace and proxy-free Taskmaster disclosure preview"]
fn taskmaster_disclosure_preview_child() {
    let proxy_mode =
        std::env::var("ORKWORKS_TASKMASTER_DISCLOSURE_PROXY_TEST").as_deref() == Ok("1");
    if !proxy_mode {
        assert_eq!(
            std::env::var("ORKWORKS_TASKMASTER_DISCLOSURE_TEST").as_deref(),
            Ok("1")
        );
    }
    use super::Store;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use tower::ServiceExt;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&workspace).unwrap();

    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let store = Arc::new(Store::new(home));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let runtime_root = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        root.join("taskmaster")
    };
    let runtime = TaskmasterRuntime::open(runtime_root);
    let selection = TaskmasterSelection {
        provider: "ollama".into(),
        model: "global-model".into(),
        reasoning_effort: None,
        ollama_base_url: Some("http://127.0.0.1:11434".into()),
    };
    let workspace_key = canonical.to_str().unwrap().to_owned();
    let mut settings = TaskmasterSettings {
        enabled: false,
        selection: Some(selection.clone()),
        ..Default::default()
    };
    settings.workspace_overrides.insert(
        workspace_key.clone(),
        WorkspaceOverride {
            selection: SelectionOverride::Set(TaskmasterSelection {
                model: "workspace-model".into(),
                ollama_base_url: Some("http://127.0.0.1:11435".into()),
                ..selection.clone()
            }),
            context_level: Some(ContextLevel::SourceCode),
            excluded_paths: Some(vec!["private.md".into()]),
            ..Default::default()
        },
    );
    runtime.replace_settings(settings.clone()).unwrap();

    let route_now = if proxy_mode {
        None
    } else {
        Some(PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).unwrap())
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let _token =
            crate::test_support::open_plan_token::set("taskmaster-disclosure-test-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let desktop = Some((
            "x-orkworks-open-plan-token",
            "taskmaster-disclosure-test-token",
        ));

        let send = |method: &'static str,
                    credential: Option<(&'static str, &'static str)>,
                    origin: Option<&'static str>| {
            let router = router.clone();
            async move {
                let mut req = Request::builder()
                    .method(method)
                    .uri("/settings/privacy/taskmaster-disclosure");
                if let Some((k, v)) = credential {
                    req = req.header(k, v);
                }
                if let Some(o) = origin {
                    req = req.header("origin", o);
                }
                let response = router
                    .oneshot(req.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                let status = response.status();
                let cache_control = response
                    .headers()
                    .get("cache-control")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let bytes = to_bytes(response.into_body(), 32 * 1024).await.unwrap();
                let body = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
                (status, cache_control, body)
            }
        };

        if proxy_mode {
            assert_eq!(
                send("GET", desktop, None).await.0,
                StatusCode::SERVICE_UNAVAILABLE
            );
            assert!(store.inspect().unwrap().grants.is_empty());
            return;
        }

        // 1. Auth, origin, and method gates.
        let session = "taskmaster-disclosure-report-session";
        crate::runtime::terminal_runtime::set_workflow_report_token(
            session,
            "taskmaster-disclosure-report-token".into(),
        );
        for cred in [
            None,
            Some(("x-orkworks-renderer-token", "renderer-token")),
            Some(("authorization", "Bearer taskmaster-disclosure-report-token")),
        ] {
            assert_eq!(send("GET", cred, None).await.0, StatusCode::UNAUTHORIZED);
        }
        crate::runtime::terminal_runtime::clear_workflow_report_token(session);
        assert_eq!(
            send("GET", desktop, Some("https://foreign.example"))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send("POST", desktop, None).await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );

        // 2. Background disabled + SourceCode override: manual populated, background null.
        let (status, cache_control, preview) = send("GET", desktop, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache_control.as_deref(), Some("no-store"));
        let top_fields: BTreeSet<_> = preview
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            top_fields,
            BTreeSet::from([
                "state",
                "dispatchIntegration",
                "workspace",
                "manual",
                "background",
            ])
        );
        assert_eq!(preview["state"], "preview-only");
        assert_eq!(preview["dispatchIntegration"], "not-integrated");
        assert_eq!(preview["workspace"], workspace_key);
        assert_eq!(preview["background"], Value::Null);
        let manual = &preview["manual"];
        let purpose_fields = BTreeSet::from([
            "purpose",
            "automatic",
            "provider",
            "model",
            "endpoint",
            "execution",
            "context",
            "exclusions",
            "disclosureVersion",
            "includesSignedReferenceKnowledge",
            "existingWorkflowApprovalGatesRetained",
            "contextLimits",
        ]);
        let limit_fields = BTreeSet::from([
            "maxWorkflowObservations",
            "maxProposedRecommendations",
            "includesRollupSnapshots",
            "maxRollupInputBytes",
            "repositoryFilesEnabled",
            "maxFiles",
            "maxSingleFileBytes",
            "maxRangeBytes",
            "maxRanges",
            "maxTotalBytes",
            "maxDepth",
            "maxPaths",
            "maxCatalogPaths",
            "maxCatalogBytes",
        ]);
        let manual_keys: BTreeSet<_> = manual
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(manual_keys, purpose_fields);
        let manual_limit_keys: BTreeSet<_> = manual["contextLimits"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(manual_limit_keys, limit_fields);
        assert_eq!(manual["purpose"], "taskmaster_manual");
        assert_eq!(manual["automatic"], false);
        assert_eq!(manual["provider"], "ollama");
        assert_eq!(manual["model"], "workspace-model");
        assert_eq!(manual["endpoint"], "http://127.0.0.1:11435");
        assert_eq!(manual["execution"], "unknown");
        assert_eq!(manual["context"], "source_code");
        assert_eq!(manual["exclusions"], json!(["private.md"]));
        assert_eq!(manual["disclosureVersion"], 1);
        assert_eq!(manual["includesSignedReferenceKnowledge"], true);
        assert_eq!(manual["existingWorkflowApprovalGatesRetained"], true);
        let manual_repo_limits = json!({
            "maxWorkflowObservations": 128,
            "maxProposedRecommendations": 16,
            "includesRollupSnapshots": true,
            "maxRollupInputBytes": 131072,
            "repositoryFilesEnabled": true,
            "maxFiles": 32,
            "maxSingleFileBytes": 65536,
            "maxRangeBytes": 8192,
            "maxRanges": 32,
            "maxTotalBytes": 65536,
            "maxDepth": 5,
            "maxPaths": 2000,
            "maxCatalogPaths": 512,
            "maxCatalogBytes": 16384,
        });
        assert_eq!(manual["contextLimits"], manual_repo_limits);
        assert!(!preview.to_string().contains("fingerprint"));
        assert!(!preview
            .to_string()
            .contains(route_now.as_ref().unwrap().transport_fingerprint()));
        assert!(preview.get("reviewToken").is_none() && preview.get("approvalToken").is_none());
        assert!(store.inspect().unwrap().grants.is_empty());

        // 3. Background enabled + SessionObservations: both manual & background populated,
        // repo files disabled while observation/recommendation/rollup bounds stay explicit.
        settings.enabled = true;
        settings
            .workspace_overrides
            .get_mut(&workspace_key)
            .unwrap()
            .context_level = Some(ContextLevel::SessionObservations);
        runtime.replace_settings(settings.clone()).unwrap();
        let (status, _, both) = send("GET", desktop, None).await;
        assert_eq!(status, StatusCode::OK);
        let bg_keys: BTreeSet<_> = both["background"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(bg_keys, purpose_fields);
        let obs_only_limits = json!({
            "maxWorkflowObservations": 16,
            "maxProposedRecommendations": 16,
            "includesRollupSnapshots": true,
            "maxRollupInputBytes": 131072,
            "repositoryFilesEnabled": false,
            "maxFiles": 0,
            "maxSingleFileBytes": 0,
            "maxRangeBytes": 0,
            "maxRanges": 0,
            "maxTotalBytes": 0,
            "maxDepth": 0,
            "maxPaths": 0,
            "maxCatalogPaths": 0,
            "maxCatalogBytes": 0,
        });
        assert_eq!(both["manual"]["context"], "session_observations");
        assert_eq!(both["manual"]["automatic"], false);
        assert_eq!(
            both["manual"]["existingWorkflowApprovalGatesRetained"],
            true
        );
        assert_eq!(both["manual"]["contextLimits"], obs_only_limits);
        assert_eq!(both["background"]["purpose"], "taskmaster_background");
        assert_eq!(both["background"]["automatic"], true);
        assert_eq!(
            both["background"]["existingWorkflowApprovalGatesRetained"],
            true
        );
        assert_eq!(both["background"]["context"], "session_observations");
        assert_eq!(both["background"]["contextLimits"], obs_only_limits);
        assert_eq!(both["background"]["exclusions"], json!(["private.md"]));

        // 4. WorkflowContext enables bounded repository files with distinct manual vs background limits.
        settings
            .workspace_overrides
            .get_mut(&workspace_key)
            .unwrap()
            .context_level = Some(ContextLevel::WorkflowContext);
        runtime.replace_settings(settings.clone()).unwrap();
        let (status, _, wf) = send("GET", desktop, None).await;
        assert_eq!(status, StatusCode::OK);
        let bg_repo_limits = json!({
            "maxWorkflowObservations": 16,
            "maxProposedRecommendations": 16,
            "includesRollupSnapshots": true,
            "maxRollupInputBytes": 131072,
            "repositoryFilesEnabled": true,
            "maxFiles": 32,
            "maxSingleFileBytes": 8192,
            "maxRangeBytes": 8192,
            "maxRanges": 32,
            "maxTotalBytes": 65536,
            "maxDepth": 5,
            "maxPaths": 2000,
            "maxCatalogPaths": 0,
            "maxCatalogBytes": 0,
        });
        assert_eq!(wf["manual"]["context"], "workflow");
        assert_eq!(wf["manual"]["contextLimits"], manual_repo_limits);
        assert_eq!(wf["background"]["context"], "workflow");
        assert_eq!(wf["background"]["contextLimits"], bg_repo_limits);

        // 5. Workspace-level enabled: Some(false) override omits background even when global enabled is true.
        settings
            .workspace_overrides
            .get_mut(&workspace_key)
            .unwrap()
            .enabled = Some(false);
        runtime.replace_settings(settings.clone()).unwrap();
        let (status, _, ws_disabled) = send("GET", desktop, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ws_disabled["manual"]["purpose"], "taskmaster_manual");
        assert_eq!(ws_disabled["background"], Value::Null);

        // 6. Mismatched workspace path vs adopted identity fails closed with 409 Conflict.
        let other_dir = temp.path().join("other-workspace");
        std::fs::create_dir(&other_dir).unwrap();
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().path = other_dir;
        }
        assert_eq!(send("GET", desktop, None).await.0, StatusCode::CONFLICT);
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().path = canonical.clone();
        }

        // 7. Unadopted workspace fails closed with 503 Service Unavailable.
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().adopted_identity = None;
        }
        assert_eq!(
            send("GET", desktop, None).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().adopted_identity = Some(identity.clone());
        }

        // 8. Cleared selection fails closed with 503 Service Unavailable.
        settings
            .workspace_overrides
            .get_mut(&workspace_key)
            .unwrap()
            .selection = SelectionOverride::Clear;
        runtime.replace_settings(settings.clone()).unwrap();
        assert_eq!(
            send("GET", desktop, None).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(store.inspect().unwrap().grants.is_empty());
    });
}

#[test]
fn taskmaster_disclosure_preview_requires_desktop_and_reports_exact_bounds() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "privacy_authority::taskmaster_route_tests::taskmaster_disclosure_preview_child",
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
        .env("ORKWORKS_TASKMASTER_DISCLOSURE_TEST", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));

    // Also verify configured ambient proxy fails closed with 503 on the HTTP route.
    let mut proxy_child = std::process::Command::new(std::env::current_exe().unwrap());
    proxy_child.args([
        "--exact",
        "privacy_authority::taskmaster_route_tests::taskmaster_disclosure_preview_child",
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
        proxy_child.env_remove(key);
    }
    let proxy_result = proxy_child
        .env("ORKWORKS_TASKMASTER_DISCLOSURE_PROXY_TEST", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:8080")
        .output()
        .unwrap();
    assert!(
        proxy_result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&proxy_result.stdout),
        String::from_utf8_lossy(&proxy_result.stderr)
    );
    assert!(String::from_utf8_lossy(&proxy_result.stdout).contains("1 passed"));
}
