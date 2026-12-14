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
    assert_eq!(manual.endpoint(), Some("http://127.0.0.1:11435"));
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
                "manualAuthorization",
                "background",
            ])
        );
        assert_eq!(preview["state"], "preview-only");
        assert_eq!(preview["dispatchIntegration"], "active");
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

#[test]
fn taskmaster_store_revoke_taskmaster_removes_both_purposes_preserves_peon_and_fences_failures() {
    use super::{Binding, Context, Error, Execution, Store, WorkspaceScope};
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    // Missing store publishes an empty revision cleanly.
    let empty = store.revoke_taskmaster(None).unwrap();
    assert!(empty.grants.is_empty());
    assert!(empty.revision.is_some());

    let scope = |name: &str| {
        let dir = temp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let identity = WorkspaceIdentity::resolve(&dir).unwrap();
        let meta = temp.path().join(format!("{name}-meta"));
        std::fs::create_dir(&meta).unwrap();
        crate::workspace_runtime::write_origin_file_if_absent(&meta, identity.canonical_path());
        WorkspaceScope::capture(&identity, &meta).unwrap()
    };
    let ws_a = scope("ws-a");
    let ws_b = scope("ws-b");
    let make_binding = |ws: &WorkspaceScope, purpose: Purpose, context: Context| Binding {
        workspace: ws.clone(),
        purpose,
        provider: "ollama".into(),
        transport_fingerprint: "a".repeat(64),
        model: "qwen".into(),
        endpoint: Some("http://127.0.0.1:11434".into()),
        execution: Execution::Unknown,
        context,
        exclusions: Vec::new(),
        disclosure_version: 1,
    };

    let s = store
        .approve(
            empty.revision,
            make_binding(&ws_a, Purpose::Peon, Context::PeonTerminal),
        )
        .unwrap();
    let s = store
        .approve(
            s.revision,
            make_binding(&ws_a, Purpose::TaskmasterManual, Context::Workflow),
        )
        .unwrap();
    let s = store
        .approve(
            s.revision,
            make_binding(&ws_a, Purpose::TaskmasterBackground, Context::Workflow),
        )
        .unwrap();
    let s = store
        .approve(
            s.revision,
            make_binding(&ws_b, Purpose::TaskmasterManual, Context::SourceCode),
        )
        .unwrap();
    assert_eq!(s.grants.len(), 4);

    // Single atomic revision removes both Taskmaster purposes across workspaces, preserving Peon.
    let revoked = store.revoke_taskmaster(s.revision).unwrap();
    assert_ne!(revoked.revision, s.revision);
    assert_eq!(revoked.grants.len(), 1);
    assert_eq!(revoked.grants[0].binding.purpose, Purpose::Peon);

    // Corrupt store: failed revoke_taskmaster retains local denial fence until matching recovery/retry.
    let seeded = store
        .approve(
            revoked.revision,
            make_binding(&ws_a, Purpose::TaskmasterManual, Context::Workflow),
        )
        .unwrap();
    std::fs::write(
        temp.path().join("privacy").join("authority.json"),
        b"corrupt",
    )
    .unwrap();
    assert!(matches!(
        store.revoke_taskmaster(seeded.revision),
        Err(Error::Invalid)
    ));
    assert!(store.locally_denied());
    // Unrelated approval cannot clear the failed Taskmaster revocation fence.
    assert!(matches!(
        store.approve(
            seeded.revision,
            make_binding(&ws_b, Purpose::Peon, Context::PeonTerminal),
        ),
        Err(Error::Unavailable)
    ));
    let token = store.inspect_corruption().unwrap();
    let recovered = store.recover_corrupt(token).unwrap();
    assert!(!store.locally_denied());
    assert!(recovered.grants.is_empty());
}

#[test]
fn taskmaster_settings_change_revokes_authority_before_durable_publication() {
    use super::{Binding, Context, Execution, Store, WorkspaceScope};
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&workspace).unwrap();

    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let store = Arc::new(Store::new(home.clone()));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let workspace_key = canonical.to_str().unwrap().to_owned();
    let (meta_root, runtime_root) = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        (root.clone(), root.join("taskmaster"))
    };
    let ws_scope = WorkspaceScope::capture(&identity, &meta_root).unwrap();
    let make_binding = |purpose: Purpose, context: Context| Binding {
        workspace: ws_scope.clone(),
        purpose,
        provider: "ollama".into(),
        transport_fingerprint: "b".repeat(64),
        model: "qwen".into(),
        endpoint: Some("http://127.0.0.1:11434".into()),
        execution: Execution::Unknown,
        context,
        exclusions: Vec::new(),
        disclosure_version: 1,
    };
    let seed_purposes = |purposes: &[Purpose]| {
        for &purpose in purposes {
            let rev = store.inspect().unwrap().revision;
            let ctx = if purpose == Purpose::Peon {
                Context::PeonTerminal
            } else {
                Context::Workflow
            };
            store.approve(rev, make_binding(purpose, ctx)).unwrap();
        }
    };
    let stored_purposes = || -> Vec<Purpose> {
        store
            .inspect()
            .unwrap()
            .grants
            .into_iter()
            .map(|g| g.binding.purpose)
            .collect()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let _token = crate::test_support::open_plan_token::set("tm-pref-revoke-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let post_settings = |settings: &TaskmasterSettings| {
            let router = router.clone();
            let body = serde_json::to_vec(settings).unwrap();
            async move {
                let req = Request::builder()
                    .method("POST")
                    .uri("/settings/taskmaster")
                    .header("content-type", "application/json")
                    .header("x-orkworks-open-plan-token", "tm-pref-revoke-token")
                    .body(Body::from(body))
                    .unwrap();
                let resp = router.oneshot(req).await.unwrap();
                let status = resp.status();
                let bytes = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
                let json = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
                (status, json)
            }
        };

        let base_selection = TaskmasterSelection {
            provider: "ollama".into(),
            model: "qwen".into(),
            reasoning_effort: None,
            ollama_base_url: Some("http://127.0.0.1:11434".into()),
        };
        let mut settings = TaskmasterSettings {
            enabled: true,
            selection: Some(base_selection.clone()),
            context_level: ContextLevel::WorkflowContext,
            ..Default::default()
        };

        // 1. Missing settings.json: revokes both Taskmaster purposes, preserves Peon.
        seed_purposes(&[
            Purpose::Peon,
            Purpose::TaskmasterManual,
            Purpose::TaskmasterBackground,
        ]);
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(stored_purposes(), vec![Purpose::Peon]);

        // 2. Unchanged save and automaticKnowledgeUpdates-only save preserve all grants.
        seed_purposes(&[Purpose::TaskmasterManual, Purpose::TaskmasterBackground]);
        let rev_before = store.inspect().unwrap().revision;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(store.inspect().unwrap().revision, rev_before);
        settings.automatic_knowledge_updates = false;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(store.inspect().unwrap().revision, rev_before);
        assert_eq!(stored_purposes().len(), 3);

        // 3. Global background off revokes ONLY TaskmasterBackground; TaskmasterManual & Peon survive.
        settings.enabled = false;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(
            stored_purposes(),
            vec![Purpose::Peon, Purpose::TaskmasterManual]
        );

        // 4. Re-enable & re-seed; workspace-level enabled=false + cadence change revokes ONLY TaskmasterBackground.
        settings.enabled = true;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        seed_purposes(&[Purpose::TaskmasterBackground]);
        settings.workspace_overrides.insert(
            workspace_key.clone(),
            WorkspaceOverride {
                enabled: Some(false),
                min_interval_minutes: Some(120),
                ..Default::default()
            },
        );
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(
            stored_purposes(),
            vec![Purpose::Peon, Purpose::TaskmasterManual]
        );

        // 5. Context level / exclusion / selection change revokes BOTH TaskmasterManual & TaskmasterBackground, preserves Peon.
        seed_purposes(&[Purpose::TaskmasterBackground]);
        settings.context_level = ContextLevel::SourceCode;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(stored_purposes(), vec![Purpose::Peon]);

        seed_purposes(&[Purpose::TaskmasterManual, Purpose::TaskmasterBackground]);
        settings
            .workspace_overrides
            .get_mut(&workspace_key)
            .unwrap()
            .excluded_paths = Some(vec!["secrets.md".into()]);
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(stored_purposes(), vec![Purpose::Peon]);

        // 6. Invalid settings (422) does NOT revoke valid grants.
        seed_purposes(&[Purpose::TaskmasterManual, Purpose::TaskmasterBackground]);
        let rev_before_invalid = store.inspect().unwrap().revision;
        let mut invalid = settings.clone();
        invalid.daily_evaluation_limit = 0;
        assert_eq!(
            post_settings(&invalid).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(store.inspect().unwrap().revision, rev_before_invalid);

        // 7. Corrupt authority store fails closed with 503, retains local denial fence,
        // and leaves settings.json and evaluations.json untouched until repaired and retried.
        let before_disk = std::fs::read(runtime_root.join("settings.json")).unwrap();
        let before_ledger = std::fs::read(runtime_root.join("evaluations.json")).unwrap();
        std::fs::write(home.join("privacy").join("authority.json"), b"malformed").unwrap();
        let mut next_model = settings.clone();
        next_model.selection = Some(TaskmasterSelection {
            model: "llama3".into(),
            ..base_selection.clone()
        });
        let (status, err_body) = post_settings(&next_model).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(err_body["error"]
            .as_str()
            .unwrap_or("")
            .contains("durably revoked"));
        assert!(store.locally_denied());
        assert_eq!(
            std::fs::read(runtime_root.join("settings.json")).unwrap(),
            before_disk
        );
        assert_eq!(
            std::fs::read(runtime_root.join("evaluations.json")).unwrap(),
            before_ledger
        );

        // Recover corruption and retry: succeeds and persists new model.
        let token = store.inspect_corruption().unwrap();
        store.recover_corrupt(token).unwrap();
        assert!(!store.locally_denied());
        assert_eq!(post_settings(&next_model).await.0, StatusCode::OK);
        let runtime = TaskmasterRuntime::open(runtime_root.clone());
        assert_eq!(
            runtime
                .status(Some(&canonical))
                .settings
                .selection
                .as_ref()
                .map(|s| s.model.as_str()),
            Some("llama3")
        );

        // 8. Unreadable/corrupt existing settings.json fails safe by revoking both Taskmaster purposes.
        seed_purposes(&[
            Purpose::Peon,
            Purpose::TaskmasterManual,
            Purpose::TaskmasterBackground,
        ]);
        std::fs::write(runtime_root.join("settings.json"), b"{not-valid-json").unwrap();
        assert_eq!(post_settings(&next_model).await.0, StatusCode::OK);
        assert_eq!(stored_purposes(), vec![Purpose::Peon]);
    });
}

#[test]
fn taskmaster_background_brain_analysis_toggle_revokes_only_background_grant_and_fails_closed() {
    use super::{Binding, Context, Execution, Store, WorkspaceScope};
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&workspace).unwrap();

    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let store = Arc::new(Store::new(home.clone()));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let (meta_root, runtime_root) = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        (root.clone(), root.join("taskmaster"))
    };
    let ws_scope = WorkspaceScope::capture(&identity, &meta_root).unwrap();
    let seed_all = || {
        for purpose in [
            Purpose::Peon,
            Purpose::TaskmasterManual,
            Purpose::TaskmasterBackground,
        ] {
            let rev = store.inspect().unwrap().revision;
            let ctx = if purpose == Purpose::Peon {
                Context::PeonTerminal
            } else {
                Context::Workflow
            };
            store
                .approve(
                    rev,
                    Binding {
                        workspace: ws_scope.clone(),
                        purpose,
                        provider: "ollama".into(),
                        transport_fingerprint: "b".repeat(64),
                        model: "qwen".into(),
                        endpoint: Some("http://127.0.0.1:11434".into()),
                        execution: Execution::Unknown,
                        context: ctx,
                        exclusions: Vec::new(),
                        disclosure_version: 1,
                    },
                )
                .unwrap();
        }
    };
    let stored_purposes = || -> Vec<Purpose> {
        store
            .inspect()
            .unwrap()
            .grants
            .into_iter()
            .map(|g| g.binding.purpose)
            .collect()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let _token = crate::test_support::open_plan_token::set("tm-brain-bg-revoke-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let post_settings = |settings: &TaskmasterSettings| {
            let router = router.clone();
            let body = serde_json::to_vec(settings).unwrap();
            async move {
                let req = Request::builder()
                    .method("POST")
                    .uri("/settings/taskmaster")
                    .header("content-type", "application/json")
                    .header("x-orkworks-open-plan-token", "tm-brain-bg-revoke-token")
                    .body(Body::from(body))
                    .unwrap();
                let resp = router.oneshot(req).await.unwrap();
                let status = resp.status();
                let bytes = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
                let json = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
                (status, json)
            }
        };

        let mut settings = TaskmasterSettings {
            enabled: true,
            background_brain_analysis: false,
            selection: Some(TaskmasterSelection {
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            ..Default::default()
        };
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);

        // Enabling backgroundBrainAnalysis revokes ONLY TaskmasterBackground.
        seed_all();
        settings.background_brain_analysis = true;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(
            stored_purposes(),
            vec![Purpose::Peon, Purpose::TaskmasterManual]
        );

        // Disabling backgroundBrainAnalysis revokes ONLY TaskmasterBackground.
        let rev = store.inspect().unwrap().revision;
        store
            .approve(
                rev,
                Binding {
                    workspace: ws_scope.clone(),
                    purpose: Purpose::TaskmasterBackground,
                    provider: "ollama".into(),
                    transport_fingerprint: "b".repeat(64),
                    model: "qwen".into(),
                    endpoint: Some("http://127.0.0.1:11434".into()),
                    execution: Execution::Unknown,
                    context: Context::Workflow,
                    exclusions: Vec::new(),
                    disclosure_version: 1,
                },
            )
            .unwrap();
        settings.background_brain_analysis = false;
        assert_eq!(post_settings(&settings).await.0, StatusCode::OK);
        assert_eq!(
            stored_purposes(),
            vec![Purpose::Peon, Purpose::TaskmasterManual]
        );

        // Corrupt authority store fails closed with 503 and leaves settings.json untouched.
        let before_disk = std::fs::read(runtime_root.join("settings.json")).unwrap();
        std::fs::write(home.join("privacy").join("authority.json"), b"malformed").unwrap();
        settings.background_brain_analysis = true;
        let (status, err_body) = post_settings(&settings).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(err_body["error"]
            .as_str()
            .unwrap_or("")
            .contains("durably revoked"));
        assert!(store.locally_denied());
        assert_eq!(
            std::fs::read(runtime_root.join("settings.json")).unwrap(),
            before_disk
        );
    });
}

#[test]
#[ignore = "child only: synthetic workspace and proxy-free Taskmaster consent approval"]
fn taskmaster_consent_approval_child() {
    assert_eq!(
        std::env::var("ORKWORKS_TASKMASTER_CONSENT_TEST").as_deref(),
        Ok("1")
    );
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
    let store = Arc::new(Store::new(home.clone()));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let workspace_key = canonical.to_str().unwrap().to_owned();
    let runtime_root = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        root.join("taskmaster")
    };
    let runtime = TaskmasterRuntime::open(runtime_root.clone());
    let selection = TaskmasterSelection {
        provider: "ollama".into(),
        model: "workspace-model".into(),
        reasoning_effort: None,
        ollama_base_url: Some("http://127.0.0.1:11435".into()),
    };
    let mut settings = TaskmasterSettings {
        enabled: false,
        selection: Some(selection.clone()),
        context_level: ContextLevel::SourceCode,
        excluded_paths: vec!["private.md".into()],
        ..Default::default()
    };
    runtime.replace_settings(settings.clone()).unwrap();

    let route_now =
        PreparedTaskmasterRoute::capture(&state, &runtime, Purpose::TaskmasterManual).unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let _token =
            crate::test_support::open_plan_token::set("taskmaster-consent-test-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let desktop = Some((
            "x-orkworks-open-plan-token",
            "taskmaster-consent-test-token",
        ));

        let send = |method: &'static str,
                    uri: &'static str,
                    credential: Option<(&'static str, &'static str)>,
                    origin: Option<&'static str>,
                    body: Vec<u8>| {
            let router = router.clone();
            async move {
                let mut req = Request::builder().method(method).uri(uri);
                if let Some((k, v)) = credential {
                    req = req.header(k, v);
                }
                if let Some(o) = origin {
                    req = req.header("origin", o);
                }
                if !body.is_empty() {
                    req = req.header("content-type", "application/json");
                }
                let response = router
                    .oneshot(req.body(Body::from(body)).unwrap())
                    .await
                    .unwrap();
                let status = response.status();
                let cache_control = response
                    .headers()
                    .get("cache-control")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
                let parsed = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
                (status, cache_control, parsed)
            }
        };

        // 1. Auth, origin, method, and strict JSON validation on review endpoint.
        let manual_req = serde_json::to_vec(&json!({"purpose": "taskmaster_manual"})).unwrap();
        let bg_req = serde_json::to_vec(&json!({"purpose": "taskmaster_background"})).unwrap();
        let session = "taskmaster-consent-report-session";
        crate::runtime::terminal_runtime::set_workflow_report_token(
            session,
            "taskmaster-consent-report-token".into(),
        );
        for cred in [
            None,
            Some(("x-orkworks-renderer-token", "renderer-token")),
            Some(("authorization", "Bearer taskmaster-consent-report-token")),
        ] {
            assert_eq!(
                send(
                    "POST",
                    "/settings/privacy/taskmaster-disclosure/review",
                    cred,
                    None,
                    manual_req.clone()
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED
            );
        }
        crate::runtime::terminal_runtime::clear_workflow_report_token(session);
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/taskmaster-disclosure/review",
                desktop,
                Some("https://foreign.example"),
                manual_req.clone()
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(
                "GET",
                "/settings/privacy/taskmaster-disclosure/review",
                desktop,
                None,
                Vec::new()
            )
            .await
            .0,
            StatusCode::METHOD_NOT_ALLOWED
        );
        for bad in [
            Vec::new(),
            b"{}".to_vec(),
            serde_json::to_vec(&json!({"purpose": "peon"})).unwrap(),
            serde_json::to_vec(&json!({"purpose": "taskmaster_manual", "model": "evil"})).unwrap(),
        ] {
            assert_eq!(
                send(
                    "POST",
                    "/settings/privacy/taskmaster-disclosure/review",
                    desktop,
                    None,
                    bad
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }

        // 2. Background disabled: background review fails closed (503); manual review succeeds (200).
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/taskmaster-disclosure/review",
                desktop,
                None,
                bg_req.clone()
            )
            .await
            .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let (status, cache_control, review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache_control.as_deref(), Some("no-store"));
        let review_keys: BTreeSet<_> = review
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            review_keys,
            BTreeSet::from([
                "state",
                "dispatchIntegration",
                "workspace",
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
                "expectedRevision",
                "reviewToken",
            ])
        );
        assert_eq!(review["state"], "review-ready");
        assert_eq!(review["dispatchIntegration"], "active");
        assert_eq!(review["workspace"], workspace_key);
        assert_eq!(review["purpose"], "taskmaster_manual");
        assert_eq!(review["automatic"], false);
        assert_eq!(review["context"], "source_code");
        assert_eq!(review["exclusions"], json!(["private.md"]));
        assert_eq!(review["expectedRevision"], Value::Null);
        assert_eq!(review["reviewToken"].as_array().unwrap().len(), 32);
        assert!(!review.to_string().contains("fingerprint"));
        assert!(!review
            .to_string()
            .contains(route_now.transport_fingerprint()));
        assert!(store.inspect().unwrap().grants.is_empty());

        // 3. Cross-queue (`approvePeon`) and cross-purpose (`approveTaskmasterBackground`)
        // redemptions are rejected (409); cross-purpose consumes the token (single-use).
        let wrong_queue = serde_json::to_vec(&json!({
            "action": "approvePeon",
            "expectedRevision": review["expectedRevision"],
            "reviewToken": review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                wrong_queue
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let wrong_purpose = serde_json::to_vec(&json!({
            "action": "approveTaskmasterBackground",
            "expectedRevision": review["expectedRevision"],
            "reviewToken": review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                wrong_purpose
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let consumed_retry = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": review["expectedRevision"],
            "reviewToken": review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                consumed_retry
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        assert!(store.inspect().unwrap().grants.is_empty());

        // 4. Unknown caller-supplied fields and omitted expectedRevision fail with 422.
        let (_, _, review2) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        for bad_approve in [
            serde_json::to_vec(&json!({
                "action": "approveTaskmasterManual",
                "expectedRevision": review2["expectedRevision"],
                "reviewToken": review2["reviewToken"],
                "model": "injected",
            }))
            .unwrap(),
            serde_json::to_vec(&json!({
                "action": "approveTaskmasterManual",
                "reviewToken": review2["reviewToken"],
            }))
            .unwrap(),
        ] {
            assert_eq!(
                send(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    bad_approve
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }

        // 5. Valid approveTaskmasterManual persists exact single-purpose grant and rejects replay.
        let approve_manual = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": review2["expectedRevision"],
            "reviewToken": review2["reviewToken"],
        }))
        .unwrap();
        let (status, cache_control, approved) = send(
            "POST",
            "/settings/privacy/authority",
            desktop,
            None,
            approve_manual.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache_control.as_deref(), Some("no-store"));
        assert_eq!(approved["dispatchIntegration"], "active");
        assert_eq!(approved["grants"].as_array().unwrap().len(), 1);
        let grant = &approved["grants"][0];
        assert_eq!(grant["purpose"], "taskmaster_manual");
        assert_eq!(grant["workspace"], workspace_key);
        assert_eq!(grant["provider"], "ollama");
        assert_eq!(grant["model"], "workspace-model");
        assert_eq!(grant["endpoint"], "http://127.0.0.1:11435");
        assert_eq!(grant["execution"], "unknown");
        assert_eq!(grant["context"], "source_code");
        assert_eq!(grant["exclusions"], json!(["private.md"]));
        assert_eq!(grant["disclosureVersion"], 1);
        // Replay rejected.
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                approve_manual
            )
            .await
            .0,
            StatusCode::CONFLICT
        );

        // 6. Enable background via POST /settings/taskmaster (preserves manual grant) and approve background independently.
        settings.enabled = true;
        let enable_body = serde_json::to_vec(&settings).unwrap();
        assert_eq!(
            send("POST", "/settings/taskmaster", desktop, None, enable_body)
                .await
                .0,
            StatusCode::OK
        );
        let (status, _, bg_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            bg_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bg_review["purpose"], "taskmaster_background");
        assert_eq!(bg_review["automatic"], true);
        assert_eq!(bg_review["contextLimits"]["maxSingleFileBytes"], 8192);
        let approve_bg = serde_json::to_vec(&json!({
            "action": "approveTaskmasterBackground",
            "expectedRevision": bg_review["expectedRevision"],
            "reviewToken": bg_review["reviewToken"],
        }))
        .unwrap();
        let (status, _, both_grants) = send(
            "POST",
            "/settings/privacy/authority",
            desktop,
            None,
            approve_bg,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(both_grants["grants"].as_array().unwrap().len(), 2);

        // 7. Settings drift invalidates pending review (409) without creating stale grant.
        let (status, _, stale_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        settings.context_level = ContextLevel::WorkflowContext;
        runtime.replace_settings(settings.clone()).unwrap();
        let stale_approve = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": stale_review["expectedRevision"],
            "reviewToken": stale_review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                stale_approve
            )
            .await
            .0,
            StatusCode::CONFLICT
        );

        // 8. Custom `"ollama"` harness override invalidates pending review (503) and blocks new reviews (503).
        let (status, _, harness_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                document.custom.push(
                    crate::harness::definition::parse_custom_definition(
                        &serde_json::to_vec(&json!({
                            "id": "ollama",
                            "name": "Custom Ollama",
                            "launch": {"kind": "platform-shell", "login": false},
                            "inference": {
                                "kind": "command",
                                "command": std::env::current_exe().unwrap(),
                                "args": ["{model}"],
                                "input": "stdin",
                                "output": "result-json-v1"
                            }
                        }))
                        .unwrap(),
                    )
                    .unwrap(),
                );
                Ok(())
            })
            .unwrap();
        let harness_approve = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": harness_review["expectedRevision"],
            "reviewToken": harness_review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                harness_approve
            )
            .await
            .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/taskmaster-disclosure/review",
                desktop,
                None,
                manual_req.clone()
            )
            .await
            .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                document.custom.retain(|h| h.id != "ollama");
                Ok(())
            })
            .unwrap();

        // 8b. Deleting or corrupting settings.json after review fails closed without writing a grant,
        // and `with_current_native_privacy_route` itself rejects missing settings.json and non-Ollama profiles.
        let (status, _, missing_settings_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let rev_before_missing = store.inspect().unwrap().revision;
        let snapshot_before_missing = runtime.manual_evaluation_snapshot(&canonical).unwrap();
        let mut bound_snapshot = snapshot_before_missing.clone();
        runtime
            .bind_ready_evaluation_provider(&state.harness_store, &canonical, &mut bound_snapshot)
            .unwrap();
        let ollama_native = bound_snapshot.native_revision.unwrap();
        // Direct guard check: non-Ollama profile is rejected even while settings.json exists.
        let mut codex_native = ollama_native.clone();
        codex_native.profile = crate::providers::native_inference::NativeProfile::Codex;
        let codex_expected = crate::taskmaster::runtime::NativePrivacyRouteExpectation {
            workspace: &canonical,
            generation: bound_snapshot.generation,
            settings: &bound_snapshot.settings,
            native: &codex_native,
            allow_disabled: true,
        };
        assert!(runtime
            .with_current_native_privacy_route(&state.harness_store, &codex_expected, || ())
            .unwrap()
            .is_none());
        // Now delete settings.json: both the direct locked guard and the HTTP approval fail closed.
        std::fs::remove_file(runtime_root.join("settings.json")).unwrap();
        let ollama_expected = crate::taskmaster::runtime::NativePrivacyRouteExpectation {
            workspace: &canonical,
            generation: bound_snapshot.generation,
            settings: &bound_snapshot.settings,
            native: &ollama_native,
            allow_disabled: true,
        };
        assert!(runtime
            .with_current_native_privacy_route(&state.harness_store, &ollama_expected, || ())
            .unwrap()
            .is_none());
        let missing_approve = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": missing_settings_review["expectedRevision"],
            "reviewToken": missing_settings_review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                missing_approve
            )
            .await
            .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(store.inspect().unwrap().revision, rev_before_missing);
        runtime.replace_settings(settings.clone()).unwrap();

        // 9. Workspace path mismatch invalidates pending review (409).
        let (status, _, ws_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let other = temp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().path = other;
        }
        let ws_approve = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": ws_review["expectedRevision"],
            "reviewToken": ws_review["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                ws_approve
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        {
            let mut guard = state.workspace.lock().unwrap();
            guard.as_mut().unwrap().path = canonical.clone();
        }

        // 10. Workspace-adoption fence (`projection_lock`) serializes approval commit.
        let (status, _, fenced_review) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let fence = state.projection_lock.lock().unwrap();
        let bg_state = state.clone();
        let rev: Option<super::Revision> =
            serde_json::from_value(fenced_review["expectedRevision"].clone()).unwrap();
        let tok: super::TaskmasterReviewToken =
            serde_json::from_value(fenced_review["reviewToken"].clone()).unwrap();
        let handle = std::thread::spawn(move || {
            super::approve_taskmaster_review(&bg_state, Purpose::TaskmasterManual, rev, tok)
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!handle.is_finished());
        drop(fence);
        assert!(handle.join().unwrap().is_ok());

        // 11. Corrupt authority store rejects both review and approve with 409 Conflict.
        let (status, _, pre_corrupt) = send(
            "POST",
            "/settings/privacy/taskmaster-disclosure/review",
            desktop,
            None,
            manual_req.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        std::fs::write(home.join("privacy").join("authority.json"), b"corrupt").unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/taskmaster-disclosure/review",
                desktop,
                None,
                manual_req.clone()
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let corrupt_approve = serde_json::to_vec(&json!({
            "action": "approveTaskmasterManual",
            "expectedRevision": pre_corrupt["expectedRevision"],
            "reviewToken": pre_corrupt["reviewToken"],
        }))
        .unwrap();
        assert_eq!(
            send(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                corrupt_approve
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
    });
}

#[test]
fn taskmaster_reviewed_disclosure_approval_enforces_auth_purpose_revalidation_and_atomicity() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "privacy_authority::taskmaster_route_tests::taskmaster_consent_approval_child",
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
        .env("ORKWORKS_TASKMASTER_CONSENT_TEST", "1")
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
#[ignore = "child only: proxy-free Taskmaster locked approval vs settings change race"]
fn taskmaster_locked_approval_vs_settings_change_child() {
    assert_eq!(
        std::env::var("ORKWORKS_TASKMASTER_RACE_TEST").as_deref(),
        Ok("1")
    );
    use super::Store;
    use std::sync::{Arc, Barrier};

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
    let (meta_root, runtime_root) = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        (root.clone(), root.join("taskmaster"))
    };
    let runtime = TaskmasterRuntime::open(runtime_root.clone());

    // Seed an unrelated Peon grant to verify it survives every concurrent round.
    let ws_scope = super::WorkspaceScope::capture(&identity, &meta_root).unwrap();
    let peon_binding = super::Binding {
        workspace: ws_scope,
        purpose: Purpose::Peon,
        provider: "ollama".into(),
        transport_fingerprint: "c".repeat(64),
        model: "peon-model".into(),
        endpoint: Some("http://127.0.0.1:11434".into()),
        execution: super::Execution::Unknown,
        context: super::Context::PeonTerminal,
        exclusions: Vec::new(),
        disclosure_version: 1,
    };
    store.approve(None, peon_binding).unwrap();

    for round in 0..8 {
        let model_a = format!("model-a-{round}");
        let model_b = format!("model-b-{round}");
        let mut settings_a = TaskmasterSettings {
            enabled: false,
            selection: Some(TaskmasterSelection {
                provider: "ollama".into(),
                model: model_a.clone(),
                reasoning_effort: None,
                ollama_base_url: Some("http://127.0.0.1:11434".into()),
            }),
            context_level: ContextLevel::WorkflowContext,
            ..Default::default()
        };
        runtime.replace_settings(settings_a.clone()).unwrap();
        let review = super::prepare_taskmaster_review(&state, Purpose::TaskmasterManual).unwrap();
        let rev: Option<super::Revision> =
            serde_json::from_value(review["expectedRevision"].clone()).unwrap();
        let tok: super::TaskmasterReviewToken =
            serde_json::from_value(review["reviewToken"].clone()).unwrap();

        settings_a.selection.as_mut().unwrap().model = model_b.clone();
        let settings_b = settings_a;

        let barrier = Arc::new(Barrier::new(2));
        let b1 = barrier.clone();
        let s1 = state.clone();
        let approve_thread = std::thread::spawn(move || {
            b1.wait();
            super::approve_taskmaster_review(&s1, Purpose::TaskmasterManual, rev, tok)
        });
        let b2 = barrier.clone();
        let s2 = state.clone();
        let r2 = TaskmasterRuntime::open(runtime_root.clone());
        let settings_thread = std::thread::spawn(move || {
            b2.wait();
            r2.replace_settings_with_durable_reconcile(settings_b, |previous, next| {
                super::revoke_taskmaster_for_settings_change(&s2, previous, next).map_err(|_| {
                    crate::taskmaster::runtime::SettingsReplaceError::Unavailable("revoked".into())
                })
            })
        });

        let approve_result = approve_thread.join().unwrap();
        // `approve_taskmaster_review` may win the lock (`Ok`), lose after the
        // concurrent settings change commits (`Conflict`), or fast-fail on the
        // overlapping in-flight `DenialIntent` (`Unavailable`).
        assert!(
            matches!(
                approve_result,
                Ok(_) | Err(super::Error::Conflict) | Err(super::Error::Unavailable)
            ),
            "unexpected concurrent approve result: {approve_result:?}"
        );
        assert!(settings_thread.join().unwrap().is_ok());
        assert!(!store.locally_denied());

        // Invariant: after settings_b is persisted, NO stale model-a grant may exist,
        // and the unrelated Peon grant must survive intact.
        let snapshot = store.inspect().unwrap();
        assert!(
            snapshot.grants.iter().all(|g| g.binding.model != model_a),
            "stale grant for {model_a} survived concurrent settings update to {model_b}"
        );
        assert!(
            snapshot
                .grants
                .iter()
                .any(|g| g.binding.purpose == Purpose::Peon),
            "unrelated Peon grant was lost during concurrent Taskmaster approval/settings change"
        );
    }
}

#[test]
fn taskmaster_review_queue_enforces_single_use_ttl_capacity_and_isolation() {
    use super::peon_route::{MAX_PENDING_REVIEWS, REVIEW_CHALLENGE_TTL};
    use super::taskmaster_route::{PendingTaskmasterReviews, TaskmasterReviewToken};
    use std::time::{Duration, Instant};

    let mut queue = PendingTaskmasterReviews::<u32>::default();
    let base = Instant::now();
    let mut tokens = Vec::new();
    for index in 0..(MAX_PENDING_REVIEWS + 2) {
        let token = TaskmasterReviewToken::generate().unwrap();
        assert_eq!(format!("{token:?}"), "TaskmasterReviewToken([redacted])");
        queue.insert(
            token,
            base + Duration::from_secs(index as u64),
            index as u32,
        );
        tokens.push(token);
    }
    assert_eq!(queue.len(), MAX_PENDING_REVIEWS);
    // Oldest entries beyond capacity were evicted.
    assert_eq!(queue.take(tokens[0], base).0, None);
    assert_eq!(queue.take(tokens[1], base).0, None);
    // Single-use: first take succeeds, replay returns None.
    assert_eq!(queue.take(tokens[2], base).0, Some(2));
    assert_eq!(queue.take(tokens[2], base).0, None);
    // TTL expiration (> 300s) evicts stale entries.
    assert_eq!(
        queue
            .take(
                tokens[3],
                base + REVIEW_CHALLENGE_TTL + Duration::from_secs(10)
            )
            .0,
        None
    );
    assert_eq!(queue.len(), 0);
}

#[test]
fn taskmaster_locked_approval_and_settings_change_serialize_without_stale_grant() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "privacy_authority::taskmaster_route_tests::taskmaster_locked_approval_vs_settings_change_child",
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
        .env("ORKWORKS_TASKMASTER_RACE_TEST", "1")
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

#[cfg(unix)]
#[test]
fn taskmaster_cli_disclosure_preview_and_reviewed_approval_for_codex_and_claude() {
    use super::taskmaster_route::{
        approve_taskmaster_review, prepare_taskmaster_review, preview_taskmaster,
        TaskmasterReviewToken,
    };
    use super::Store;
    use std::sync::Arc;

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    let bin_dir = temp.path().join("bin");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&bin_dir).unwrap();

    let codex_stub = bin_dir.join("codex-stub");
    let claude_stub = bin_dir.join("claude-stub");
    crate::test_support::write_test_executable(&codex_stub, "#!/bin/sh\nexit 0\n");
    crate::test_support::write_test_executable(&claude_stub, "#!/bin/sh\nexit 0\n");

    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let metadata_root = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        let root = current.metadata.root_path();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
        root
    };
    let user_data = temp.path().join("user-data");
    std::fs::create_dir_all(&user_data).unwrap();
    let store = Arc::new(Store::new(user_data));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());
    state
        .brain_analysis
        .set_test_executable("codex", codex_stub.clone());
    state
        .brain_analysis
        .set_test_executable("claude-code", claude_stub.clone());

    let runtime = TaskmasterRuntime::open(metadata_root.join("taskmaster"));
    let mut settings = TaskmasterSettings::default();
    settings.enabled = true;
    settings.background_brain_analysis = false;
    settings.selection = Some(TaskmasterSelection {
        provider: "codex".into(),
        model: "gpt-5.4".into(),
        reasoning_effort: Some("medium".into()),
        ollama_base_url: None,
    });
    runtime.replace_settings(settings.clone()).unwrap();

    // Preview exposes manual CLI disclosure and omits background when backgroundBrainAnalysis == false.
    let preview = preview_taskmaster(&state).expect("codex CLI disclosure preview");
    assert_eq!(preview["state"], "preview-only");
    assert_eq!(preview["dispatchIntegration"], "active");
    assert_eq!(preview["workspace"], canonical.to_str().unwrap());
    assert!(preview["background"].is_null());
    let manual = &preview["manual"];
    assert_eq!(manual["purpose"], "taskmaster_manual");
    assert_eq!(manual["automatic"], false);
    assert_eq!(manual["provider"], "codex");
    assert_eq!(manual["model"], "gpt-5.4");
    assert!(manual["endpoint"].is_null());
    assert_eq!(manual["execution"], "unknown");
    assert_eq!(manual["context"], "source_code");
    assert_eq!(manual["exclusions"], serde_json::json!([]));
    assert_eq!(manual["disclosureVersion"], 2);
    assert_eq!(manual["includesSignedReferenceKnowledge"], true);
    assert_eq!(manual["existingWorkflowApprovalGatesRetained"], true);
    assert_eq!(manual["contextLimits"]["mode"], "cli_read_only");
    assert_eq!(manual["contextLimits"]["reasoningEffort"], "medium");
    assert_eq!(manual["contextLimits"]["maxWorkflowObservations"], 10);
    assert_eq!(
        manual["contextLimits"]["maxObservationDescriptionChars"],
        240
    );
    assert_eq!(manual["contextLimits"]["maxObservationEvidenceChars"], 300);
    assert_eq!(
        manual["contextLimits"]["embeddedBrainPageBudgetBytes"],
        153600
    );
    assert_eq!(manual["contextLimits"]["maxBackgroundRunsPerDay"], 0);
    assert_eq!(manual["contextLimits"]["backgroundCooldownMinutes"], 0);
    assert_eq!(
        manual["contextLimits"]["cliDirectReadOnlyRepositoryInspection"],
        true
    );
    assert_eq!(manual["contextLimits"]["sidecarFileCapsEnforced"], false);
    let serialized = preview.to_string();
    assert!(!serialized.contains("transportFingerprint"));
    assert!(!serialized.contains(&codex_stub.display().to_string()));

    // Background review is unavailable while backgroundBrainAnalysis == false.
    assert_eq!(
        prepare_taskmaster_review(&state, Purpose::TaskmasterBackground),
        Err(Error::Unavailable)
    );

    // Manual review + approval persists a TaskmasterManual grant with endpoint == None.
    let review = prepare_taskmaster_review(&state, Purpose::TaskmasterManual).unwrap();
    assert_eq!(review["state"], "review-ready");
    assert_eq!(review["provider"], "codex");
    assert!(review["endpoint"].is_null());
    let token: TaskmasterReviewToken =
        serde_json::from_value(review["reviewToken"].clone()).unwrap();
    let approved =
        approve_taskmaster_review(&state, Purpose::TaskmasterManual, None, token).unwrap();
    assert_eq!(approved.grants.len(), 1);
    assert_eq!(
        approved.grants[0].binding.purpose,
        Purpose::TaskmasterManual
    );
    assert_eq!(approved.grants[0].binding.provider, "codex");
    assert_eq!(approved.grants[0].binding.model, "gpt-5.4");
    assert_eq!(approved.grants[0].binding.endpoint, None);
    assert_eq!(approved.grants[0].binding.context, Context::SourceCode);
    assert!(approved.grants[0].binding.exclusions.is_empty());
    assert_eq!(approved.grants[0].binding.disclosure_version, 2);

    // Enabling backgroundBrainAnalysis exposes background preview & independent approval.
    settings.background_brain_analysis = true;
    runtime.replace_settings(settings.clone()).unwrap();
    let preview_bg = preview_taskmaster(&state).unwrap();
    assert_eq!(preview_bg["background"]["purpose"], "taskmaster_background");
    assert_eq!(preview_bg["background"]["automatic"], true);
    assert_eq!(
        preview_bg["background"]["contextLimits"]["maxBackgroundRunsPerDay"],
        4
    );
    assert_eq!(
        preview_bg["background"]["contextLimits"]["backgroundCooldownMinutes"],
        60
    );

    let bg_review = prepare_taskmaster_review(&state, Purpose::TaskmasterBackground).unwrap();
    let bg_token: TaskmasterReviewToken =
        serde_json::from_value(bg_review["reviewToken"].clone()).unwrap();
    let bg_approved = approve_taskmaster_review(
        &state,
        Purpose::TaskmasterBackground,
        approved.revision,
        bg_token,
    )
    .unwrap();
    assert_eq!(bg_approved.grants.len(), 2);

    // Changing reasoning effort invalidates an in-flight review before approval.
    let stale_review = prepare_taskmaster_review(&state, Purpose::TaskmasterManual).unwrap();
    let stale_token: TaskmasterReviewToken =
        serde_json::from_value(stale_review["reviewToken"].clone()).unwrap();
    settings.selection.as_mut().unwrap().reasoning_effort = Some("high".into());
    runtime.replace_settings(settings.clone()).unwrap();
    assert_eq!(
        approve_taskmaster_review(
            &state,
            Purpose::TaskmasterManual,
            bg_approved.revision,
            stale_token,
        ),
        Err(Error::Conflict)
    );

    // Claude Code preview & approval work identically with reasoningEffort: null.
    settings.selection = Some(TaskmasterSelection {
        provider: "claude-code".into(),
        model: "claude-sonnet-4-6".into(),
        reasoning_effort: None,
        ollama_base_url: None,
    });
    settings.background_brain_analysis = false;
    runtime.replace_settings(settings).unwrap();
    let claude_preview = preview_taskmaster(&state).unwrap();
    assert_eq!(claude_preview["manual"]["provider"], "claude-code");
    assert!(claude_preview["manual"]["endpoint"].is_null());
    assert!(claude_preview["manual"]["contextLimits"]["reasoningEffort"].is_null());
    assert!(claude_preview["background"].is_null());
}
