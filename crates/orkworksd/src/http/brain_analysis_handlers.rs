//! Electron-authorized, selected-workspace-only Brain analysis HTTP endpoints (#3045 / ADR 0133).

use crate::taskmaster::brain_analysis::BrainAnalysisCancelResponse;
use crate::taskmaster::readiness_rubric::CONCEPT_IDS;
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use std::sync::Arc;

pub(crate) async fn get_status(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
        state.brain_analysis.status(&state, runtime.root_path())
    })
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) async fn trigger(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    if !body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
        let runtime_root = runtime.root_path().to_path_buf();
        state
            .brain_analysis
            .trigger_manual(state.clone(), runtime_root)
    })
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) const MAX_FOCUS_BODY_BYTES: usize = 512;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FocusedBrainAnalysisRequest {
    snapshot_id: String,
    concept_id: String,
}

pub(crate) async fn focus(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    let input =
        match super::parse_bounded_json::<FocusedBrainAnalysisRequest>(&body, MAX_FOCUS_BODY_BYTES)
        {
            Ok(input) => input,
            Err(super::BoundedJsonError::TooLarge) => {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            }
            Err(super::BoundedJsonError::InvalidJson) => {
                return StatusCode::BAD_REQUEST.into_response();
            }
        };
    if input.snapshot_id.is_empty()
        || input.snapshot_id.len() > 128
        || input.snapshot_id.trim() != input.snapshot_id
        || input.snapshot_id.chars().any(char::is_control)
        || !CONCEPT_IDS.contains(&input.concept_id.as_str())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
        let runtime_root = runtime.root_path().to_path_buf();
        state.brain_analysis.trigger_focused(
            state.clone(),
            runtime_root,
            input.snapshot_id,
            input.concept_id,
        )
    })
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) async fn cancel(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    if !body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        match super::taskmaster_settings_handlers::workspace_path(&state) {
            Some(path) => state.brain_analysis.cancel(&state, &path),
            None => BrainAnalysisCancelResponse {
                cancelled: false,
                run_id: None,
            },
        }
    })
    .await
    {
        Ok(result) => Json(result).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) const MAX_RETENTION_PREVIEW_BODY_BYTES: usize = 128;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RetentionPreviewRequest {
    days: u16,
}

pub(crate) async fn retention_preview(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    let input = match super::parse_bounded_json::<RetentionPreviewRequest>(
        &body,
        MAX_RETENTION_PREVIEW_BODY_BYTES,
    ) {
        Ok(input) => input,
        Err(super::BoundedJsonError::TooLarge) => {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        Err(super::BoundedJsonError::InvalidJson) => {
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    if input.days > 999 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    Json(crate::taskmaster::retention_preview::preview(state, input.days).await).into_response()
}

#[cfg(test)]
mod tests {
    use crate::http::api_auth::ApiAccess;
    use crate::taskmaster::brain_analysis::{
        BrainAnalysisAdmission, BrainAnalysisCancelResponse, BrainAnalysisStatusResponse,
    };
    use crate::taskmaster::brain_analysis_store::{BrainAnalysisRunState, BrainAnalysisStore};
    use crate::taskmaster::knowledge::test_support::{activation, bundle_value, TEST_PUBLIC_KEY};
    use crate::taskmaster::readiness_rubric::CONCEPT_IDS;
    use crate::taskmaster::runtime::{TaskmasterRuntime, TaskmasterSelection, TaskmasterSettings};
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tower::ServiceExt;

    fn make_signed_bundle(version: &str, sequence: u64) -> serde_json::Value {
        let mut bundle = bundle_value("valid-activation.json");
        bundle["formatVersion"] = serde_json::json!(2);
        bundle["version"] = serde_json::json!(version);
        bundle["sequence"] = serde_json::json!(sequence);
        bundle["capabilities"] =
            serde_json::json!(["taskmaster-assessment-v1", "taskmaster-readiness-v1"]);
        let pages = bundle["pages"].as_array().cloned().unwrap_or_default();
        let first_id = pages[0]["id"].as_str().unwrap().to_string();
        let first_sha = pages[0]["sha256"].as_str().unwrap().to_string();
        bundle["readinessRubric"] = serde_json::json!({
            "id": "brain-agent-readiness",
            "revision": sequence,
            "concepts": CONCEPT_IDS.iter().map(|id| {
                serde_json::json!({
                    "conceptId": id,
                    "pageId": first_id,
                    "pageSha256": first_sha,
                    "levels": ["Implicit", "Discoverable", "Usable", "Integrated", "Adaptive"]
                })
            }).collect::<Vec<_>>()
        });
        bundle
    }

    fn init_git_repo(dir: &Path) -> String {
        let repo = git2::Repository::init(dir).unwrap();
        fs::write(dir.join("AGENTS.md"), "# Agent Guide\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("AGENTS.md")).unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "initial", &tree, &[])
            .unwrap()
            .to_string()
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) -> String {
        let repo = git2::Repository::open(dir).unwrap();
        fs::write(dir.join(name), content).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(name)).unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &[&parent])
            .unwrap()
            .to_string()
    }

    fn valid_analysis_json(title: &str) -> String {
        serde_json::json!({
            "summary": "Repository baseline verified via HTTP route test.",
            "concepts": CONCEPT_IDS.iter().map(|id| {
                serde_json::json!({
                    "conceptId": id,
                    "maturity": 3,
                    "rationale": format!("Evidence checked for {id}."),
                    "nextStep": format!("Improve {id}."),
                    "evidencePaths": ["AGENTS.md"]
                })
            }).collect::<Vec<_>>(),
            "recommendations": [
                {
                    "title": title,
                    "summary": "Add automated verification.",
                    "proposedImprovement": "Add scripts/verify.sh.",
                    "expectedBenefit": "Consistent verification.",
                    "targetSurface": "tooling",
                    "priority": "high",
                    "conceptIds": ["verification"],
                    "evidencePaths": ["AGENTS.md"],
                    "verificationHint": "Run scripts/verify.sh."
                }
            ]
        })
        .to_string()
    }

    #[cfg(unix)]
    fn write_stub_codex_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let script = dir.join(name);
        crate::test_support::write_test_executable(&script, &format!("#!/bin/sh\n{body}\n"));
        script
    }

    fn configure_test_runtime(runtime_root: &Path, background_enabled: bool) {
        let runtime = TaskmasterRuntime::open_fixture(runtime_root.to_path_buf());
        let bundle = make_signed_bundle("brain-5", 1);
        runtime
            .activate_knowledge(&activation(bundle, false))
            .unwrap();
        let mut settings = TaskmasterSettings::default();
        settings.enabled = true;
        settings.background_brain_analysis = background_enabled;
        settings.selection = Some(TaskmasterSelection {
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            ollama_base_url: None,
        });
        runtime.replace_settings(settings).unwrap();
    }

    #[tokio::test]
    async fn retention_preview_handler_bounds_body_before_decoding() {
        let _token = crate::test_support::open_plan_token::set("preview-http-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "x-orkworks-open-plan-token",
            "preview-http-token".parse().unwrap(),
        );
        // Call the handler directly: its parser must enforce the same bound
        // even when the route's transport body-limit layer is not present.
        for (size, expected) in [(128, StatusCode::OK), (129, StatusCode::PAYLOAD_TOO_LARGE)] {
            let mut body = br#"{"days":0}"#.to_vec();
            body.resize(size, b' ');
            let response = super::retention_preview(
                axum::extract::State(state.clone()),
                headers.clone(),
                body.into(),
            )
            .await;
            assert_eq!(response.status(), expected, "body size {size}");
        }
    }

    #[tokio::test]
    async fn retention_preview_route_requires_desktop_auth_and_strict_days() {
        let _token = crate::test_support::open_plan_token::set("preview-http-token").await;
        let dir = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&path);
        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-only-token".into()),
        );
        let request = |body: &'static str, authority: bool| {
            let mut req = Request::builder()
                .method("POST")
                .uri("/taskmaster/brain-retention-preview");
            if authority {
                req = req.header("x-orkworks-open-plan-token", "preview-http-token");
            } else {
                req = req.header("x-orkworks-renderer-token", "renderer-only-token");
            }
            req.body(Body::from(body)).unwrap()
        };
        let auth = router
            .clone()
            .oneshot(request(r#"{"days":30}"#, false))
            .await
            .unwrap();
        assert_eq!(auth.status(), StatusCode::UNAUTHORIZED);
        for body in [
            r#"{"days":-1}"#,
            r#"{"days":1000}"#,
            r#"{"days":1.5}"#,
            r#"{"days":30,"path":"other"}"#,
            r#"{"days":30,"days":1}"#,
            r#"{"days":30} {}"#,
            r#"{}"#,
        ] {
            assert_eq!(
                router
                    .clone()
                    .oneshot(request(body, true))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::BAD_REQUEST,
                "{body}"
            );
        }
        let result = router
            .clone()
            .oneshot(request(r#"{"days":0}"#, true))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(result.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(value["outcome"], "off");
        assert!(value["counts"].is_null());
        let result = router
            .clone()
            .oneshot(request(r#"{"days":30}"#, true))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(result.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(value["outcome"], "unavailable");
        assert!(value["counts"].is_null());
    }

    #[tokio::test]
    async fn retention_preview_route_reads_leased_workspace_without_creating_report() {
        let _token = crate::test_support::open_plan_token::set("preview-http-token").await;
        let dir = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&path);
        let root = {
            let mut guard = state.workspace.lock().unwrap();
            let ws = guard.as_mut().unwrap();
            let root = ws.metadata.root_path();
            ws.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&root).unwrap(),
            ));
            ws.adopted_identity = Some(Arc::new(
                crate::workspace_runtime::WorkspaceIdentity::resolve(&path).unwrap(),
            ));
            root
        };
        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-only-token".into()),
        );
        let result = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/taskmaster/brain-retention-preview")
                    .header("x-orkworks-open-plan-token", "preview-http-token")
                    .body(Body::from(r#"{"days":30}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(result.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert_eq!(value["outcome"], "available", "{value}");
            assert_eq!(value["counts"]["eligible"], 0);
        } else {
            assert_eq!(value["outcome"], "unavailable");
            assert_eq!(value["reason"], "unsupported_platform");
            assert!(value["counts"].is_null());
        }
        assert!(!root.join("brain-analysis.json").exists());
    }

    #[tokio::test]
    async fn brain_analysis_routes_require_electron_auth_and_reject_non_empty_post_bodies() {
        let _token = crate::test_support::open_plan_token::set("brain-http-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-only-token".into()),
        );

        // Unauthenticated requests fail with 401.
        for (method, uri) in [
            ("GET", "/taskmaster/brain-analysis"),
            ("POST", "/taskmaster/brain-analysis"),
            ("POST", "/taskmaster/brain-analysis/cancel"),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "unauthenticated {method} {uri}"
            );
        }

        // Renderer token alone is NOT sufficient for privileged Brain analysis routes.
        for (method, uri) in [
            ("GET", "/taskmaster/brain-analysis"),
            ("POST", "/taskmaster/brain-analysis"),
            ("POST", "/taskmaster/brain-analysis/cancel"),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("x-orkworks-renderer-token", "renderer-only-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "renderer-only token on {method} {uri}"
            );
        }

        // Non-empty POST bodies fail with 400.
        for uri in [
            "/taskmaster/brain-analysis",
            "/taskmaster/brain-analysis/cancel",
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("x-orkworks-open-plan-token", "brain-http-token")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::BAD_REQUEST,
                "non-empty body on POST {uri}"
            );
        }

        // Authorized GET /taskmaster/brain-analysis succeeds with typed status JSON.
        let status_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/taskmaster/brain-analysis")
                    .header("x-orkworks-open-plan-token", "brain-http-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let bytes = to_bytes(status_resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let parsed: BrainAnalysisStatusResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            parsed.workspace_path.as_deref(),
            Some(dir.path().to_str().unwrap())
        );
        assert!(!parsed.configured);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn brain_analysis_http_trigger_status_and_cancel_round_trip() {
        let _token = crate::test_support::open_plan_token::set("brain-roundtrip-token").await;
        let dir = tempfile::tempdir().unwrap();
        init_git_repo(dir.path());
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        state
            .brain_analysis
            .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.into()));

        let runtime_root = crate::taskmaster::assessment_access::runtime_for(&state)
            .root_path()
            .to_path_buf();
        configure_test_runtime(&runtime_root, false);

        let bin_dir = tempfile::tempdir().unwrap();
        let marker = bin_dir.path().join("started");
        let script = write_stub_codex_script(
            bin_dir.path(),
            "codex-slow",
            &format!("touch '{}'\nsleep 30", marker.display()),
        );
        state.brain_analysis.set_test_executable("codex", script);

        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-token".into()),
        );

        // POST /taskmaster/brain-analysis starts a run.
        let trigger_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/taskmaster/brain-analysis")
                    .header("x-orkworks-open-plan-token", "brain-roundtrip-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trigger_resp.status(), StatusCode::OK);
        let admission: BrainAnalysisAdmission = serde_json::from_slice(
            &to_bytes(trigger_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(admission.outcome, "started");
        let run_id = admission.run_id.clone().expect("run_id");

        // Wait until child process starts.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(marker.exists(), "stub CLI should have started");

        // GET /taskmaster/brain-analysis reports the active running state.
        let status_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/taskmaster/brain-analysis")
                    .header("x-orkworks-open-plan-token", "brain-roundtrip-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status: BrainAnalysisStatusResponse = serde_json::from_slice(
            &to_bytes(status_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(status.configured);
        assert_eq!(
            status.run.as_ref().map(|r| r.state),
            Some(BrainAnalysisRunState::Running)
        );

        // POST /taskmaster/brain-analysis/cancel cancels the active run.
        let cancel_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/taskmaster/brain-analysis/cancel")
                    .header("x-orkworks-open-plan-token", "brain-roundtrip-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cancel_resp.status(), StatusCode::OK);
        let cancel: BrainAnalysisCancelResponse = serde_json::from_slice(
            &to_bytes(cancel_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(cancel.cancelled);
        assert_eq!(cancel.run_id.as_deref(), Some(run_id.as_str()));

        // A second cancel returns cancelled: false.
        let cancel_again = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/taskmaster/brain-analysis/cancel")
                    .header("x-orkworks-open-plan-token", "brain-roundtrip-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cancel_again.status(), StatusCode::OK);
        let cancel_second: BrainAnalysisCancelResponse = serde_json::from_slice(
            &to_bytes(cancel_again.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(!cancel_second.cancelled);
        assert!(cancel_second.run_id.is_none());
    }

    async fn isolated_fixture_home(test: &str) -> Option<std::path::PathBuf> {
        crate::test_support::isolated_git_fixture::home(
            &format!("http::brain_analysis_handlers::tests::{test}"),
            "orkworks-brain-handler-fixture-",
            "brain_analysis_handlers.rs",
        )
        .await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn workspace_selection_and_git_head_change_trigger_background_brain_analysis() {
        let Some(_home) = isolated_fixture_home(
            "workspace_selection_and_git_head_change_trigger_background_brain_analysis",
        )
        .await
        else {
            return;
        };
        let _token = crate::test_support::open_plan_token::set("brain-bg-hook-token").await;
        let dir = tempfile::tempdir().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        let first_head = init_git_repo(&canonical);

        // Pre-populate the workspace's test taskmaster runtime dir so POST /workspace
        // sees backgroundBrainAnalysis = true immediately upon selection.
        let global_dir = crate::workspace_runtime::orkworks_global_dir(&canonical).unwrap();
        let runtime_root = global_dir.join("taskmaster");
        configure_test_runtime(&runtime_root, true);

        let bin_dir = tempfile::tempdir().unwrap();
        let payload_path = bin_dir.path().join("payload.json");
        let codex_line = serde_json::json!({
            "type": "item.completed",
            "item": {
                "type": "agent_message",
                "text": valid_analysis_json("Add verify script")
            }
        })
        .to_string();
        fs::write(&payload_path, format!("{codex_line}\n")).unwrap();
        let script = write_stub_codex_script(
            bin_dir.path(),
            "codex-fast",
            &format!("cat '{}'", payload_path.display()),
        );

        let state = crate::test_support::test_app_state_with_workspace(&canonical);
        *state.workspace.lock().unwrap() = None;
        state
            .brain_analysis
            .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.into()));
        state.brain_analysis.set_test_executable("codex", script);

        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-token".into()),
        );

        // Selecting the workspace via POST /workspace must trigger background Brain analysis non-blockingly.
        let select_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/workspace")
                    .header("content-type", "application/json")
                    .header("x-orkworks-renderer-token", "renderer-token")
                    .body(Body::from(
                        serde_json::json!({
                            "path": canonical.display().to_string(),
                            "workspaceIdentity": canonical.display().to_string(),
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(select_resp.status(), StatusCode::OK);

        let store = BrainAnalysisStore::open(&global_dir);
        let deadline = Instant::now() + Duration::from_secs(10);
        while store.load().unwrap_or_default().snapshots.is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let after_select = store.load().unwrap_or_default();
        assert_eq!(
            after_select.snapshots.len(),
            1,
            "workspace selection should trigger background Brain analysis"
        );
        assert_eq!(
            after_select.snapshots[0].git_head.as_deref(),
            Some(first_head.as_str())
        );

        // Age the saved timestamps past the 60-minute cooldown so a Git HEAD change can trigger again.
        let old_ts = "2020-01-01T00:00:00Z".to_string();
        let mut aged = after_select;
        if let Some(run) = aged.current_run.as_mut() {
            run.started_at = old_ts.clone();
            run.completed_at = Some(old_ts.clone());
        }
        for snap in &mut aged.snapshots {
            snap.started_at = old_ts.clone();
            snap.completed_at = old_ts.clone();
        }
        fs::write(
            global_dir.join("brain-analysis.json"),
            serde_json::to_vec_pretty(&aged).unwrap(),
        )
        .unwrap();

        // Advance Git HEAD and trigger git status refresh via session projection / git-changes capture.
        let second_head = commit_file(&canonical, "README.md", "# Updated\n", "second commit");
        assert_ne!(first_head, second_head);

        // Create a minimal session metadata entry so GET /sessions refreshes GitContextCache and observes HEAD.
        let now = chrono::Utc::now().to_rfc3339();
        let session_meta = crate::test_support::test_session_metadata(
            "sess-git-head-hook",
            "Test",
            canonical.display().to_string(),
            "idle",
            now.clone(),
            now,
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session_meta);
        state.git_context_cache.lock().unwrap().clear();

        let list_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/sessions")
                    .header("x-orkworks-renderer-token", "renderer-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);

        let deadline = Instant::now() + Duration::from_secs(10);
        while store.load().unwrap_or_default().snapshots.len() < 2 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let after_head_change = store.load().unwrap_or_default();
        assert_eq!(
            after_head_change.snapshots.len(),
            2,
            "observed Git HEAD change should trigger background Brain analysis"
        );
        assert_eq!(
            after_head_change.snapshots[1].git_head.as_deref(),
            Some(second_head.as_str())
        );
    }

    #[tokio::test]
    async fn brain_analysis_focus_route_enforces_auth_bounds_and_validation() {
        let _token = crate::test_support::open_plan_token::set("brain-focus-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-only-token".into()),
        );

        let build_req = |body: String, auth: Option<(&str, &str)>| {
            let mut req = Request::builder()
                .method("POST")
                .uri("/taskmaster/brain-analysis/focus");
            if let Some((header, value)) = auth {
                req = req.header(header, value);
            }
            req.body(Body::from(body)).unwrap()
        };

        // Unauthenticated and renderer-only requests fail with 401.
        for auth in [
            None,
            Some(("x-orkworks-renderer-token", "renderer-only-token")),
        ] {
            let resp = router
                .clone()
                .oneshot(build_req(
                    r#"{"snapshotId":"snap-1","conceptId":"context-discovery"}"#.into(),
                    auth,
                ))
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }

        // Invalid bodies fail with 400.
        for invalid in [
            "",
            "{}",
            r#"{"snapshotId":"","conceptId":"context-discovery"}"#,
            r#"{"snapshotId":"snap-1","conceptId":"not-a-concept"}"#,
            r#"{"snapshotId":"snap-1","conceptId":"context-discovery","extra":true}"#,
        ] {
            let resp = router
                .clone()
                .oneshot(build_req(
                    invalid.into(),
                    Some(("x-orkworks-open-plan-token", "brain-focus-token")),
                ))
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "body: {invalid}");
        }

        // Oversized body fails with 413.
        let oversized = format!(
            r#"{{"snapshotId":"{}","conceptId":"context-discovery"}}"#,
            "a".repeat(600)
        );
        let resp = router
            .clone()
            .oneshot(build_req(
                oversized,
                Some(("x-orkworks-open-plan-token", "brain-focus-token")),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Well-formed body reaches trigger_focused and returns typed admission JSON.
        let ok = router
            .oneshot(build_req(
                r#"{"snapshotId":"snap-missing","conceptId":"context-discovery"}"#.into(),
                Some(("x-orkworks-open-plan-token", "brain-focus-token")),
            ))
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let admission: BrainAnalysisAdmission =
            serde_json::from_slice(&to_bytes(ok.into_body(), 64 * 1024).await.unwrap()).unwrap();
        assert_eq!(admission.outcome, "unavailable");
    }
}
