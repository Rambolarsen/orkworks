use super::{
    peon_dispatch::{
        run_peon_output_for_caller, run_peon_output_for_capture, run_peon_title_for_caller,
        PeonPrivacyBlockReason,
    },
    peon_route::PreparedPeonRoute,
    Purpose, Store,
};
use crate::{
    providers::{
        AttemptOutcome, PeonAppliedState, PeonSelection, ProviderCapacityState,
        ProviderSettingsEntry, ProviderSettingsPayload,
    },
    session_types::PeonSchedulerState,
    workspace_runtime::WorkspaceIdentity,
    AppState,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

fn read_http_request(stream: &mut std::net::TcpStream) -> Option<[u8; 32]> {
    let mut received = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                received.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let headers = String::from_utf8_lossy(&received[..end]);
                        for line in headers.lines() {
                            if let Some((name, value)) = line.split_once(':') {
                                if name.eq_ignore_ascii_case("content-length") {
                                    content_length = value.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if received.len() >= end + content_length {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    let body = received.get(header_end?..)?;
    let request: serde_json::Value = serde_json::from_slice(body).ok()?;
    let prompt = request.get("prompt")?.as_str()?;
    use sha2::{Digest, Sha256};
    Some(Sha256::digest(prompt.as_bytes()).into())
}

struct LoopbackOllama {
    origin: String,
    hits: Arc<AtomicUsize>,
    prompt_sha256: Arc<Mutex<Option<[u8; 32]>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LoopbackOllama {
    fn start(
        response_json: String,
        on_request: Option<Arc<dyn Fn(&AtomicBool) + Send + Sync>>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let prompt_sha256 = Arc::new(Mutex::new(None));
        let received_digest = prompt_sha256.clone();
        let hits_clone = hits.clone();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        hits_clone.fetch_add(1, Ordering::AcqRel);
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        *received_digest.lock().unwrap() = read_http_request(&mut stream);
                        if let Some(cb) = &on_request {
                            cb(&stop_clone);
                        }
                        if stop_clone.load(Ordering::Acquire) {
                            break;
                        }
                        let body = serde_json::json!({
                            "response": response_json,
                            "done": true,
                        })
                        .to_string();
                        let reply = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(reply.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{}", addr.port()),
            hits,
            prompt_sha256,
            stop,
            handle: Some(handle),
        }
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::Acquire)
    }
}

impl Drop for LoopbackOllama {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn setup_adopted_state(root: &Path, origin: &str, model: &str) -> (Arc<AppState>, Arc<Store>) {
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity);
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
    }
    let store_dir = root.join("privacy-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let store = Arc::new(Store::new(store_dir));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());
    configure_ollama(&state, origin, model, true);
    (state, store)
}

fn insert_test_session(
    state: &Arc<AppState>,
    session_id: &str,
    lifecycle_phase: &str,
    lines: &[&str],
) -> crate::runtime::session_runtime::RuntimeGeneration {
    insert_test_session_with_commands(state, session_id, lifecycle_phase, lines).0
}

fn insert_test_session_with_commands(
    state: &Arc<AppState>,
    session_id: &str,
    lifecycle_phase: &str,
    lines: &[&str],
) -> (
    crate::runtime::session_runtime::RuntimeGeneration,
    tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
) {
    let workspace_path = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .path
        .display()
        .to_string();
    let (mut runtime, commands) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
    let generation = runtime.run_generation();
    let mut output_buffer = crate::peon::RingBuffer::new(200);
    for line in lines {
        output_buffer.push(line.to_string());
        runtime.peon_output_revision = runtime.peon_output_revision.saturating_add(1);
    }
    let (kill_tx, _) = tokio::sync::watch::channel(false);
    let mut metadata = crate::test_support::test_session_metadata(
        session_id,
        "Test session",
        workspace_path,
        "running",
        "2026-12-06T00:00:00Z",
        "2026-12-06T00:00:00Z",
    );
    metadata.lifecycle_phase = lifecycle_phase.to_string();
    if lifecycle_phase == "ending" {
        metadata.lifecycle = "stopping".to_string();
        metadata.pending_terminal_status = Some("ended".to_string());
    }
    let mut info = crate::session_types::SessionInfo::baseline_from_metadata(&metadata);
    info.lifecycle_phase = lifecycle_phase.to_string();
    state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .write_session(&metadata);
    state.sessions.lock().unwrap().insert(
        session_id.to_string(),
        crate::SessionHandle {
            info,
            kill_tx,
            output_buffer,
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime,
            terminal_attached: false,
            resume_in_progress: false,
            capacity: crate::capacity_state::CapacityState::default(),
            active_work_hook: false,
        },
    );
    if lifecycle_phase == "active" {
        let past = tokio::time::Instant::now()
            - Duration::from_secs(state.peon.config.interval_secs.saturating_add(5));
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(session_id.to_string(), past);
    }
    (generation, commands)
}

fn configure_ollama(state: &AppState, origin: &str, model: &str, enabled: bool) {
    let status = state.providers.apply_settings(ProviderSettingsPayload {
        revision: 1,
        peon_selection: Some(PeonSelection {
            provider: "ollama".into(),
            model: model.into(),
            reasoning_effort: None,
            ollama_base_url: Some(origin.into()),
        }),
        providers: vec![
            ProviderSettingsEntry {
                id: "ollama".into(),
                enabled,
                fallback_order: 0,
                model: Some(model.into()),
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            },
            ProviderSettingsEntry {
                id: "codex".into(),
                enabled: true,
                fallback_order: 1,
                model: None,
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            },
        ],
        ..ProviderSettingsPayload::default()
    });
    assert!(status.last_apply_error.is_none());
    state
        .providers
        .set_peon_applied_for_privacy_tests(PeonAppliedState {
            provider: Some("ollama".into()),
            model: Some(model.into()),
            reasoning_effort: None,
            ollama_base_url: Some(origin.into()),
            applied_at: Some("2026-12-06T00:00:00Z".into()),
            connection_revision: 1,
        });
}

fn run_proxy_free_child(test_name: &str, extra_env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.arg("--exact")
        .arg(test_name)
        .arg("--ignored")
        .arg("--nocapture");
    for var in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("ORKWORKS_PEON_DISPATCH_TEST", "1");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "child {test_name} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn peon_ollama_blocked_states_never_hit_receiver_or_fallback() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_ollama_blocked_states_child",
        &[],
    );
}

#[test]
#[ignore = "child only: controlled proxy-free loopback Peon dispatch verification"]
fn peon_ollama_blocked_states_child() {
    assert_eq!(
        std::env::var("ORKWORKS_PEON_DISPATCH_TEST").as_deref(),
        Ok("1")
    );
    let server = LoopbackOllama::start(
        r#"{"status":"working","summary":"Should never send"}"#.into(),
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let (state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
    let applied = state.providers.get_applied();

    // 1. Disabled Ollama -> SkippedDisabled (not privacy blocked), 0 hits.
    configure_ollama(&state, &server.origin, "qwen-peon", false);
    let disabled_applied = state.providers.get_applied();
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        disabled_applied,
        None,
        None,
        || true,
    );
    assert!(out.blocked.is_none());
    assert_eq!(
        out.run_result.attempts[0].outcome,
        AttemptOutcome::SkippedDisabled
    );
    assert_eq!(server.hits(), 0);
    configure_ollama(&state, &server.origin, "qwen-peon", true);

    // 2. Missing authority store -> AwaitingAcknowledgement on both title and output, 0 hits, no fallback.
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || true,
    );
    assert_eq!(
        out.blocked,
        Some(PeonPrivacyBlockReason::AwaitingAcknowledgement)
    );
    assert!(out.run_result.inference.is_none());
    assert_eq!(out.run_result.attempts.len(), 1);
    assert_eq!(
        out.run_result.attempts[0].outcome,
        AttemptOutcome::BlockedPrivacy
    );
    assert_eq!(server.hits(), 0);

    let title = run_peon_title_for_caller(
        &state,
        "fix login timeout",
        &[],
        applied.clone(),
        None,
        || true,
    );
    assert_eq!(
        title.blocked,
        Some(PeonPrivacyBlockReason::AwaitingAcknowledgement)
    );
    assert_eq!(server.hits(), 0);

    // 3. Grant for different model -> ChangedRouteOrScope, 0 hits.
    let route = PreparedPeonRoute::capture(&state).unwrap();
    let mut wrong_model = route.binding().unwrap();
    wrong_model.model = "other-model".into();
    let rev = store.inspect().unwrap().revision;
    let snap = store.approve(rev, wrong_model).unwrap();
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || true,
    );
    assert_eq!(
        out.blocked,
        Some(PeonPrivacyBlockReason::ChangedRouteOrScope)
    );
    assert_eq!(server.hits(), 0);

    // 4. RecoveryRequired -> RecoveryUnavailable, 0 hits.
    let pending_id = uuid::Uuid::new_v4();
    store.simulate_pending(pending_id).unwrap();
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || true,
    );
    assert_eq!(
        out.blocked,
        Some(PeonPrivacyBlockReason::RecoveryUnavailable)
    );
    assert_eq!(server.hits(), 0);

    // 5. Corrupt authority -> AuthorityUnavailable, 0 hits, and failed revoke arms locally_denied -> Revoked.
    let _ = store.recover_empty(pending_id).unwrap();
    std::fs::write(store.document_path(), b"corrupt").unwrap();
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || true,
    );
    assert_eq!(
        out.blocked,
        Some(PeonPrivacyBlockReason::AuthorityUnavailable)
    );
    assert_eq!(server.hits(), 0);

    // 6. Locally denied -> Revoked, 0 hits.
    let _ = store.revoke_purpose(snap.revision, Purpose::Peon);
    assert!(store.locally_denied());
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || true,
    );
    assert_eq!(out.blocked, Some(PeonPrivacyBlockReason::Revoked));
    assert_eq!(server.hits(), 0);

    // 7. Caller invalidation -> cancelled (not privacy-blocked), 0 hits.
    let out = run_peon_output_for_caller(
        &state,
        &["cargo test".into()],
        applied.clone(),
        None,
        None,
        || false,
    );
    assert!(out.cancelled);
    assert!(out.blocked.is_none());
    assert_eq!(server.hits(), 0);
}

#[test]
fn peon_ollama_proxy_env_blocks_before_send_with_proxy_unqualified() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_ollama_proxy_env_child",
        &[("HTTP_PROXY", "http://127.0.0.1:8888")],
    );
}

#[test]
#[ignore = "child only: controlled proxy environment Peon dispatch verification"]
fn peon_ollama_proxy_env_child() {
    assert_eq!(
        std::env::var("ORKWORKS_PEON_DISPATCH_TEST").as_deref(),
        Ok("1")
    );
    let server = LoopbackOllama::start(
        r#"{"status":"working","summary":"Proxy should block"}"#.into(),
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let (state, _store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
    let applied = state.providers.get_applied();
    let out =
        run_peon_output_for_caller(&state, &["cargo test".into()], applied, None, None, || true);
    assert_eq!(out.blocked, Some(PeonPrivacyBlockReason::ProxyUnqualified));
    assert_eq!(server.hits(), 0);
}

fn runtime_capture_scope(
    state: &AppState,
    session_id: &str,
    grant_revision: super::Revision,
) -> crate::peon_evaluation_capture::Scope {
    let workspace_instance = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .workflow_observations
        .instance_id();
    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    let applied = state.providers.get_applied();
    crate::peon_evaluation_capture::Scope {
        workspace_instance,
        session_id: session_id.into(),
        session_created_at: session.info.created_at.clone(),
        runtime: session.runtime.identity(),
        grant_revision,
        connection_revision: applied.connection_revision,
        selected_provider: applied.provider.unwrap(),
        selected_model: applied.model,
        selected_effort: applied.reasoning_effort,
    }
}

#[test]
fn peon_capture_main_only_access_revalidates_grant_and_consumes_once() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_capture_access_child",
        &[],
    );
}

#[test]
#[ignore = "child only: main-only synthetic capture access"]
fn peon_capture_access_child() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let hold = Arc::new(AtomicBool::new(false));
        let provider_hold = hold.clone();
        let server = LoopbackOllama::start(
            r#"{"observedStatus":"working","confidence":0.9}"#.into(),
            Some(Arc::new(move |stop| {
                while provider_hold.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(5));
                }
            })),
        );
        let dir = tempfile::tempdir().unwrap();
        let (state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
        let sid = "capture-access-sid";
        insert_test_session(&state, sid, "active", &["first safe synthetic row"]);
        // Retain the actual command receiver so the route sees an open runtime.
        let (mut runtime, _rx) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        runtime.peon_output_revision = 1;
        state.sessions.lock().unwrap().get_mut(sid).unwrap().runtime = runtime;
        let _token = crate::test_support::open_plan_token::set("capture-main-test-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("capture-renderer-test-token".into()),
        );
        let request = |session: &str, body: Value, header_name: &str, value: &str| {
            let req = Request::builder()
                .method("POST")
                .uri(format!("/sessions/{session}/peon-evaluation-capture"))
                .header("content-type", "application/json")
                .header(header_name, value)
                .body(Body::from(body.to_string()))
                .unwrap();
            router.clone().oneshot(req)
        };
        let main = |session: &str, body: Value| {
            request(
                session,
                body,
                "x-orkworks-open-plan-token",
                "capture-main-test-token",
            )
        };
        assert_eq!(
            request(
                sid,
                json!({"action":"reserve"}),
                crate::http::api_auth::RENDERER_TOKEN_HEADER,
                "capture-renderer-test-token"
            )
            .await
            .unwrap()
            .status(),
            StatusCode::UNAUTHORIZED
        );
        crate::runtime::terminal_runtime::set_workflow_report_token(
            sid,
            "test-reporter-capture-token".into(),
        );
        assert_eq!(
            request(
                sid,
                json!({"action":"reserve"}),
                "authorization",
                "Bearer test-reporter-capture-token"
            )
            .await
            .unwrap()
            .status(),
            StatusCode::UNAUTHORIZED
        );
        crate::runtime::terminal_runtime::clear_workflow_report_token(sid);
        assert_eq!(
            main(sid, json!({"action":"reserve"}))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            main(
                sid,
                json!({"action":"reserve","grantRevision":"not-authority"})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::BAD_REQUEST
        );
        let binding = PreparedPeonRoute::capture(&state)
            .unwrap()
            .binding()
            .unwrap();
        store.approve(None, binding.clone()).unwrap();
        assert_eq!(
            main(sid, json!({"action":"arm"})).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        // Actual loopback HTTP listener: lose the arm receipt without losing the
        // server-side mutation. Known-ID revoke works even without the receipt.
        // Then close the listener before revoke and prove expiry without any
        // provider dispatch, renewal, or renderer request.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let capture_url = format!(
            "http://{}/sessions/{sid}/peon-evaluation-capture",
            listener.local_addr().unwrap()
        );
        // Test-only impairment: the real handler commits the arm, but
        // the transport withholds all response bytes until the client times out.
        let http_router = router.clone().layer(axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| async move {
                let withhold = request.headers().contains_key("x-synthetic-drop-arm-ack");
                let response = next.run(request).await;
                if withhold && response.status() == StatusCode::OK {
                    std::future::pending::<()>().await;
                }
                response
            },
        ));
        let mut listener_task = tokio::spawn(async move {
            axum::serve(listener, http_router).await.unwrap();
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let send = |body: Value| {
            client
                .post(&capture_url)
                .header("x-orkworks-open-plan-token", "capture-main-test-token")
                .json(&body)
                .send()
        };
        for revoke_reachable in [true, false] {
            let reserved = send(json!({"action":"reserve"})).await.unwrap();
            assert_eq!(reserved.status(), StatusCode::OK);
            let body: Value = reserved.json().await.unwrap();
            let id = body["captureId"].as_str().unwrap();
            let lost_ack = client
                .post(&capture_url)
                .header("x-orkworks-open-plan-token", "capture-main-test-token")
                .header("x-synthetic-drop-arm-ack", "1")
                .json(&json!({"action":"arm","captureId":id}))
                .send()
                .await;
            assert!(
                lost_ack.is_err_and(|error| error.is_timeout()),
                "client must time out before any arm response is received"
            );
            let status = main(sid, json!({"action":"status","captureId":id}))
                .await
                .unwrap();
            let status: Value =
                serde_json::from_slice(&to_bytes(status.into_body(), 2048).await.unwrap()).unwrap();
            assert_eq!(status["state"], "armed");
            if revoke_reachable {
                assert_eq!(
                    send(json!({"action":"revoke","captureId":id}))
                        .await
                        .unwrap()
                        .status(),
                    StatusCode::NO_CONTENT
                );
                assert_eq!(
                    send(json!({"action":"arm","captureId":id}))
                        .await
                        .unwrap()
                        .status(),
                    StatusCode::CONFLICT
                );
            } else {
                listener_task.abort();
                let _ = (&mut listener_task).await;
                assert!(send(json!({"action":"revoke","captureId":id}))
                    .await
                    .is_err());
                tokio::time::sleep(Duration::from_secs(8)).await;
                let _ = state.peon.evaluation_capture.expire().unwrap();
                let status = main(sid, json!({"action":"status","captureId":id}))
                    .await
                    .unwrap();
                let status: Value =
                    serde_json::from_slice(&to_bytes(status.into_body(), 2048).await.unwrap())
                        .unwrap();
                assert_eq!(status["state"], "unavailable");
                assert_eq!(status["reason"], "expired");
                assert_eq!(
                    main(
                        sid,
                        json!({"action":"renew","captureId":id,"leaseSequence":1})
                    )
                    .await
                    .unwrap()
                    .status(),
                    StatusCode::CONFLICT
                );
            }
        }
        assert_eq!(server.hits(), 0);

        let reserve = main(sid, json!({"action":"reserve"})).await.unwrap();
        assert_eq!(reserve.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(reserve.into_body(), 2048).await.unwrap()).unwrap();
        let id = body["captureId"].as_str().unwrap().to_owned();
        assert_eq!(body["state"], "reserved");
        assert!(state
            .peon
            .evaluation_capture
            .armed_for_output(sid, u64::MAX)
            .unwrap()
            .is_none());
        assert_eq!(
            main(
                sid,
                json!({"action":"renew","captureId":id,"leaseSequence":1})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::CONFLICT
        );
        let arm = main(sid, json!({"action":"arm","captureId":id}))
            .await
            .unwrap();
        assert_eq!(arm.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(arm.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(body["captureId"], id);
        assert_eq!(body["state"], "armed");
        assert_eq!(
            main(
                sid,
                json!({"action":"renew","captureId":id,"leaseSequence":1})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            main(
                sid,
                json!({"action":"renew","captureId":id,"leaseSequence":1})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(server.hits(), 0, "reserve/arm/renew must not dispatch");
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {})
            .await;
        assert_eq!(server.hits(), 1);
        let preview = main(sid, json!({"action":"preview","captureId":id}))
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        assert_eq!(preview.headers().get("cache-control").unwrap(), "no-store");
        let packet: Value =
            serde_json::from_slice(&to_bytes(preview.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(
            packet["payload"]["preparedRows"],
            json!(["first safe synthetic row"])
        );
        assert_eq!(
            main(
                "different-session",
                json!({"action":"revoke","captureId":id})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::CONFLICT
        );
        // Ordinary session lock contention must not erase a ready packet.
        // Both maintenance and direct reads must fail closed until the live
        // scope can be checked again.
        let capture_id = id.clone().try_into().unwrap();
        {
            let _sessions = state.sessions.lock().unwrap();
            crate::peon_evaluation_capture::access::maintain(&state);
            assert!(state
                .peon
                .evaluation_capture
                .active_scope()
                .unwrap()
                .is_some());
            assert!(
                crate::peon_evaluation_capture::access::preview(&state, sid, capture_id).is_err()
            );
            assert!(crate::peon_evaluation_capture::access::consume_for_export(
                &state, sid, capture_id
            )
            .is_err());
        }
        assert_eq!(
            main(sid, json!({"action":"preview","captureId":id}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        // Unrelated Taskmaster mutations do not replace the exact Peon grant.
        store
            .revoke_taskmaster(store.inspect().unwrap().revision)
            .unwrap();
        assert_eq!(
            main(sid, json!({"action":"preview","captureId":id}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        // Actual store revocation must remove the ready bytes, not just hide them.
        let revoked = store
            .revoke_purpose(store.inspect().unwrap().revision, Purpose::Peon)
            .unwrap();
        assert!(state
            .peon
            .evaluation_capture
            .active_scope()
            .unwrap()
            .is_none());
        assert_ne!(
            main(sid, json!({"action":"preview","captureId":id}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        store.approve(revoked.revision, binding).unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut(sid).unwrap();
            h.output_buffer.push("second safe synthetic row".into());
            h.runtime.peon_output_revision += 1;
        }
        state.peon.last_output.write().unwrap().insert(
            sid.into(),
            tokio::time::Instant::now() - Duration::from_secs(3600),
        );
        let reserve = main(sid, json!({"action":"reserve"})).await.unwrap();
        assert_eq!(reserve.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(reserve.into_body(), 2048).await.unwrap()).unwrap();
        let id = body["captureId"].as_str().unwrap().to_owned();
        assert_eq!(body["state"], "reserved");
        let arm = main(sid, json!({"action":"arm","captureId":id}))
            .await
            .unwrap();
        assert_eq!(arm.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(arm.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(body["captureId"], id);
        assert_eq!(body["state"], "armed");
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {})
            .await;
        assert_eq!(server.hits(), 2);
        let consumed = main(sid, json!({"action":"consumeForExport","captureId":id}))
            .await
            .unwrap();
        assert_eq!(consumed.status(), StatusCode::OK);
        let packet: Value =
            serde_json::from_slice(&to_bytes(consumed.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(
            packet["payload"]["preparedRows"],
            json!(["second safe synthetic row"])
        );
        assert_ne!(
            main(sid, json!({"action":"consumeForExport","captureId":id}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(server.hits(), 2);

        // A capture armed after preparation must not claim the in-flight attempt.
        let append = |line: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut(sid).unwrap();
            h.output_buffer.push(line.into());
            h.runtime.peon_output_revision += 1;
            drop(sessions);
            state.peon.last_output.write().unwrap().insert(
                sid.into(),
                tokio::time::Instant::now() - Duration::from_secs(3600),
            );
        };
        append("already in flight");
        eprintln!("PROBE in-flight pass starts");
        hold.store(true, Ordering::Release);
        let running = tokio::spawn(
            crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {}),
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while server.hits() < 3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        // The in-flight attempt briefly locks the sessions map on every currency
        // poll. Capture access refuses with 409 instead of waiting for that lock
        // and leaves the slot untouched, so retry like a real caller. A lasting
        // conflict still reaches the caller's status assertion.
        let main = &main;
        let main_when_free = |body: Value| async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                let response = main(sid, body.clone()).await.unwrap();
                if response.status() != StatusCode::CONFLICT
                    || tokio::time::Instant::now() >= deadline
                {
                    return response;
                }
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
        };
        let reserve = main_when_free(json!({"action":"reserve"})).await;
        assert_eq!(reserve.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(reserve.into_body(), 2048).await.unwrap()).unwrap();
        let id = body["captureId"].as_str().unwrap().to_owned();
        assert_eq!(body["state"], "reserved");
        let arm = main_when_free(json!({"action":"arm","captureId":id})).await;
        assert_eq!(arm.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(arm.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(body["captureId"], id);
        assert_eq!(body["state"], "armed");
        eprintln!("PROBE arm done");
        hold.store(false, Ordering::Release);
        running.await.unwrap();
        eprintln!("PROBE in-flight pass done");
        let status = main(sid, json!({"action":"status","captureId":id}))
            .await
            .unwrap();
        let body: Value =
            serde_json::from_slice(&to_bytes(status.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(body["state"], "armed");
        let in_flight_attempt = state.peon.diagnostic_snapshot_for_tests(sid);
        append("next eligible output");
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {})
            .await;
        assert_eq!(
            server.hits(),
            4,
            "the next pass sent no request; scheduler after the in-flight attempt: \
             {in_flight_attempt:?}; after the next pass: {:?}",
            state.peon.diagnostic_snapshot_for_tests(sid)
        );
        let preview = main(sid, json!({"action":"preview","captureId":id}))
            .await
            .unwrap();
        let packet: Value =
            serde_json::from_slice(&to_bytes(preview.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(
            packet["payload"]["preparedRows"],
            json!(["next eligible output"])
        );
        // A separate store instance has no registered memory owner. The live
        // read fence must still refuse the old grant before exposing any bytes.
        let external_store = Store::new(dir.path().join("privacy-store"));
        external_store
            .revoke_purpose(external_store.inspect().unwrap().revision, Purpose::Peon)
            .unwrap();
        assert!(state
            .peon
            .evaluation_capture
            .active_scope()
            .unwrap()
            .is_some());
        assert_ne!(
            main(sid, json!({"action":"preview","captureId":id}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert!(state
            .peon
            .evaluation_capture
            .active_scope()
            .unwrap()
            .is_none());
        assert_eq!(server.hits(), 4);

        // A revoke unable to acquire the already-held admission owner sets a
        // local global denial. Even if it clears the previously empty slot
        // before the admitted reservation callback creates it, no slot may survive.
        let binding = PreparedPeonRoute::capture(&state)
            .unwrap()
            .binding()
            .unwrap();
        let approved = store
            .approve(external_store.inspect().unwrap().revision, binding.clone())
            .unwrap();
        let grant = store.capture(&binding).unwrap().unwrap();
        let scope = runtime_capture_scope(&state, sid, grant);
        let result = crate::privacy_authority::with_peon_capture_grant(&state, None, |_, _, _| {
            assert_eq!(
                store.revoke_purpose(approved.revision, Purpose::Peon),
                Err(super::Error::Unavailable)
            );
            state.peon.evaluation_capture.reserve(scope).unwrap()
        });
        assert!(result.is_err());
        assert!(state
            .peon
            .evaluation_capture
            .active_scope()
            .unwrap()
            .is_none());
    });
}

#[test]
fn peon_runtime_capture_binds_prepared_attempt_and_exact_grant() {
    let output = run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_runtime_capture_binding_child",
        &[],
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("synthetic Peon log sink active"));
    assert_no_capture_markers(&output.stdout, &[CAPTURE_CUSTODY_ROW], "sidecar stdout");
    assert_no_capture_markers(&output.stderr, &[CAPTURE_CUSTODY_ROW], "sidecar stderr");
}

const CAPTURE_CUSTODY_ROW: &str = "Synthetic Peon custody fixture pebble 49f2d7c0";

fn assert_no_capture_markers(bytes: &[u8], markers: &[&str], surface: &str) {
    for marker in markers {
        assert!(
            !bytes
                .windows(marker.len())
                .any(|window| window == marker.as_bytes()),
            "synthetic capture marker escaped into {surface}",
        );
    }
}

fn assert_no_capture_files(root: &Path, markers: &[&str]) -> usize {
    let mut files = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        let path = entry.path();
        let label = path.to_string_lossy();
        assert_no_capture_markers(label.as_bytes(), markers, "fixture path");
        if kind.is_dir() {
            files += assert_no_capture_files(&path, markers);
        } else if kind.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            assert_no_capture_markers(&bytes, markers, &label);
            files += 1;
        }
    }
    files
}

#[test]
#[ignore = "child only: synthetic runtime capture binding"]
fn peon_runtime_capture_binding_child() {
    use crate::peon_evaluation_capture::{Status, Unavailable};
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(std::io::stderr)
        .try_init()
        .unwrap();
    tracing::info!("synthetic Peon log sink active");
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let alias = rt.block_on(async {
        let server = LoopbackOllama::start(
            r#"{"observedStatus":"working","confidence":0.9,"workflowObservations":[{"kind":"repetition","description":"Repeated unchanged check","evidence":"cargo test repeated without changes","reportedImpact":"medium","confidence":0.8}]}"#.into(),
            None,
        );
        let (state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
        let binding = PreparedPeonRoute::capture(&state).unwrap().binding().unwrap();
        store.approve(None, binding.clone()).unwrap();
        let grant = store.capture(&binding).unwrap().unwrap();
        let sid = "capture-runtime-1";
        let rows = [
            "cargo test repeated without changes",
            "no files changed",
            CAPTURE_CUSTODY_ROW,
        ];
        insert_test_session(&state, sid, "active", &rows);
        let scope = runtime_capture_scope(&state, sid, grant);
        let id = state.peon.evaluation_capture.arm_for_tests(scope.clone(), 0).unwrap();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
        assert_eq!(server.hits(), 1, "capture must use the scheduled attempt only");
        assert_eq!(state.peon.evaluation_capture.status(&scope, id), Ok(Status::Ready));
        let bytes = state.peon.evaluation_capture.preview(&scope, id).unwrap();
        let packet: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(packet["payload"]["preparedRows"], serde_json::json!(rows));
        assert_eq!(packet["payload"]["promptSha256"], hex::encode(server.prompt_sha256.lock().unwrap().unwrap()));
        assert_eq!(packet["payload"]["parsedCandidates"][0]["evidence"], rows[0]);
        let alias = packet["payload"]["captureAlias"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(alias).is_ok());
        let markers = [CAPTURE_CUSTODY_ROW, alias];
        let diagnostics = serde_json::to_vec(&state.peon.diagnostics.read().unwrap()[sid].snapshot)
            .unwrap();
        assert_no_capture_markers(&diagnostics, &markers, "Peon diagnostic snapshot");
        assert!(assert_no_capture_files(dir.path(), &markers) > 0);

        assert!(crate::session_application::SessionApplication::new(state.clone())
            .transition_session_status(sid, Some(scope.runtime.run_generation), "ended").await);
        assert_eq!(state.sessions.lock().unwrap()[sid].info.lifecycle_phase, "ending");
        assert!(state.peon.evaluation_capture.preview(&scope, id).is_err(), "entering ending must revoke ready bytes before final cleanup");

        // A newly approved identical route is not the old capture's grant.
        let sid = "capture-runtime-2";
        insert_test_session(&state, sid, "active", &rows);
        let scope = runtime_capture_scope(&state, sid, grant);
        let id = state.peon.evaluation_capture.arm_for_tests(scope.clone(), 0).unwrap();
        let snap = store.inspect().unwrap();
        let revoked = store.revoke_purpose(snap.revision, Purpose::Peon).unwrap();
        store.approve(revoked.revision, binding.clone()).unwrap();
        assert_ne!(store.capture(&binding).unwrap(), Some(grant));
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
        assert_eq!(server.hits(), 2, "ordinary inference continues after regrant");
        assert_eq!(state.peon.evaluation_capture.status(&scope, id), Ok(Status::Unavailable(Unavailable::DispatchUnavailable)));
        assert!(state.peon.evaluation_capture.preview(&scope, id).is_err());

        // A blocked ordinary attempt consumes the armed slot without sending.
        let sid = "capture-runtime-3";
        insert_test_session(&state, sid, "active", &rows);
        let grant = store.capture(&binding).unwrap().unwrap();
        let scope = runtime_capture_scope(&state, sid, grant);
        let id = state.peon.evaluation_capture.arm_for_tests(scope.clone(), 0).unwrap();
        store.revoke_purpose(store.inspect().unwrap().revision, Purpose::Peon).unwrap();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(state.clone(), |_, _| {}).await;
        assert_eq!(server.hits(), 2, "blocked capture must not dispatch or retry");
        assert_eq!(state.peon.evaluation_capture.status(&scope, id), Ok(Status::Unavailable(Unavailable::DispatchUnavailable)));
        assert!(state.peon.evaluation_capture.preview(&scope, id).is_err());
        alias.to_owned()
    });
    drop(rt);
    assert!(assert_no_capture_files(dir.path(), &[CAPTURE_CUSTODY_ROW, &alias]) > 0);
}

#[test]
fn peon_capture_dispatch_proof_is_opt_in_and_revocable() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_capture_dispatch_proof_child",
        &[],
    );
}

#[test]
#[ignore = "child only: synthetic admitted Peon output capture proof"]
fn peon_capture_dispatch_proof_child() {
    assert_eq!(
        std::env::var("ORKWORKS_PEON_DISPATCH_TEST").as_deref(),
        Ok("1")
    );
    let server = LoopbackOllama::start(
        r#"{"observedStatus":"working","confidence":0.9,"workflowObservations":[{"kind":"repetition","description":"Repeated unchanged check","evidence":"cargo test repeated without changes","reportedImpact":"medium","confidence":0.8},{"kind":"not_a_kind"}]}"#.into(),
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let (state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
    let rows = vec![
        "cargo test repeated without changes".into(),
        "no files changed".into(),
    ];
    let applied = state.providers.get_applied();
    let blocked = run_peon_output_for_capture(&state, &rows, applied.clone(), None, None, || true);
    assert!(blocked.capture_output(&state, &rows, || true).is_none());
    assert_eq!(server.hits(), 0);
    let binding = PreparedPeonRoute::capture(&state)
        .unwrap()
        .binding()
        .unwrap();
    let grant = store.approve(None, binding).unwrap();
    let ordinary = run_peon_output_for_caller(&state, &rows, applied.clone(), None, None, || true);
    assert!(ordinary.run_result.inference.is_some());
    assert!(ordinary.capture_output(&state, &rows, || true).is_none());
    let title =
        run_peon_title_for_caller(&state, "summarize", &rows, applied.clone(), None, || true);
    assert!(title.run_result.inference.is_some());
    assert!(title.capture_output(&state, &rows, || true).is_none());
    let captured = run_peon_output_for_capture(&state, &rows, applied, None, None, || true);
    assert_eq!(server.hits(), 3, "capture must not add a second dispatch");
    let proof = captured
        .capture_output(&state, &rows, || true)
        .expect("admitted output proof");
    assert_eq!(
        Some(proof.prompt_sha256),
        *server.prompt_sha256.lock().unwrap()
    );
    assert_eq!(proof.prepared_rows, rows);
    assert_eq!(
        proof.candidates.len(),
        1,
        "only parsed candidates belong to the proof"
    );
    assert_eq!(proof.candidates[0].evidence, rows[0]);
    assert_eq!(proof.provider.provider_model.as_deref(), Some("qwen-peon"));
    assert!(captured.capture_output(&state, &rows, || false).is_none());
    store.revoke_purpose(grant.revision, Purpose::Peon).unwrap();
    assert!(captured.capture_output(&state, &rows, || true).is_none());
    assert_eq!(server.hits(), 3);
}

#[test]
fn peon_ollama_admitted_and_revoked_publication_across_title_output_and_final_scan() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::peon_ollama_admitted_and_revoked_child",
        &[],
    );
}

#[test]
#[ignore = "child only: controlled loopback Peon title/output/final-scan admission & discard"]
fn peon_ollama_admitted_and_revoked_child() {
    assert_eq!(
        std::env::var("ORKWORKS_PEON_DISPATCH_TEST").as_deref(),
        Ok("1")
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let server = LoopbackOllama::start(
            r#"{"observedStatus":"working","summary":"Refactored auth middleware","confidence":0.9}"#.into(),
            None,
        );
        let dir = tempfile::tempdir().unwrap();
        let (state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");

        // Approve exact Peon grant for adopted workspace + loopback route.
        let route = PreparedPeonRoute::capture(&state).unwrap();
        let binding = route.binding().unwrap();
        let grant_snap = store.approve(None, binding.clone()).unwrap();
        let applied = state.providers.get_applied();

        // 1. Admitted title inference sends once, returns inference + valid publication receipt.
        let title_state = state.clone();
        let title_applied = applied.clone();
        let title_out = tokio::task::spawn_blocking(move || {
            run_peon_title_for_caller(
                &title_state,
                "refactor auth middleware",
                &[],
                title_applied,
                None,
                || true,
            )
        })
        .await
        .unwrap();
        assert!(title_out.blocked.is_none());
        assert_eq!(
            title_out
                .run_result
                .inference
                .as_ref()
                .and_then(|i| i.summary.as_deref()),
            Some("Refactored auth middleware")
        );
        assert!(title_out
            .admission
            .as_ref()
            .unwrap()
            .revalidate_for_publication(&state)
            .is_ok());
        assert_eq!(server.hits(), 1);

        // 2. Admitted output inference sends once and revalidates before publication.
        let out_state = state.clone();
        let out_applied = applied.clone();
        let output_out = tokio::task::spawn_blocking(move || {
            run_peon_output_for_caller(
                &out_state,
                &["running cargo test".into()],
                out_applied,
                None,
                None,
                || true,
            )
        })
        .await
        .unwrap();
        assert!(output_out.blocked.is_none());
        assert_eq!(server.hits(), 2);
        let receipt = output_out.admission.unwrap();
        assert!(receipt.revalidate_for_publication(&state).is_ok());

        // 3. Revoking Peon grant invalidates the already-captured publication receipt -> stale discard!
        let _ = store.revoke_purpose(grant_snap.revision, Purpose::Peon).unwrap();
        assert_eq!(
            receipt.revalidate_for_publication(&state),
            Err(PeonPrivacyBlockReason::DiscardedAfterSend)
        );

        // 4. Live peon_runtime diagnostic transition on blocked + multi-tick backoff stability.
        let rev = store.inspect().unwrap().revision;
        let approved = store.approve(rev, binding.clone()).unwrap();
        let sid = "sess-peon-privacy-1";
        insert_test_session(&state, sid, "active", &["running tests"]);
        // First revoke to verify live peon_runtime records Blocked (not Failed) with 0 hits.
        let _ = store.revoke_purpose(approved.revision, Purpose::Peon).unwrap();
        let hits_before_blocked = server.hits();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_blocked);
        let diag = state.peon.diagnostic_snapshot_for_tests(sid).unwrap();
        assert_eq!(diag.scheduler_state, PeonSchedulerState::Blocked);
        assert_eq!(
            diag.reason.as_deref(),
            Some("privacy_awaiting_acknowledgement")
        );
        assert!(diag.error_summary.is_none());
        assert_eq!(diag.attempt_count, Some(1));

        // Second pass while still Blocked must stay in backoff without re-selecting or flickering.
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_blocked);
        let diag_after_second_tick = state.peon.diagnostic_snapshot_for_tests(sid).unwrap();
        assert_eq!(
            diag_after_second_tick.scheduler_state,
            PeonSchedulerState::Blocked
        );
        assert_eq!(diag_after_second_tick.attempt_count, Some(1));

        // 5. Re-approve + clear backoff -> admitted pass succeeds and records last_successful_inference_at.
        let rev = store.inspect().unwrap().revision;
        let approved2 = store.approve(rev, binding.clone()).unwrap();
        state.peon.clear_privacy_blocked_backoff();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_blocked + 1);
        let diag_completed = state.peon.diagnostic_snapshot_for_tests(sid).unwrap();
        assert_eq!(
            diag_completed.scheduler_state,
            PeonSchedulerState::Completed
        );
        let prior_last_success = diag_completed.last_successful_inference_at.clone();
        assert!(prior_last_success.is_some());

        // Push fresh output and revoke inside before_output_persist -> response discarded,
        // metadata untouched, Blocked(privacy_discarded_after_send), and last_successful_inference_at restored!
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(sid).unwrap();
            handle.info.summary = Some("Previous summary".into());
            handle.output_buffer.push("second output wave".into());
            handle.runtime.peon_output_revision =
                handle.runtime.peon_output_revision.saturating_add(1);
        }
        {
            let past = tokio::time::Instant::now()
                - Duration::from_secs(state.peon.config.interval_secs.saturating_add(5));
            state
                .peon
                .last_output
                .write()
                .unwrap()
                .insert(sid.to_string(), past);
        }
        let store_for_hook = store.clone();
        let rev_for_hook = approved2.revision;
        let revoked_once = Arc::new(AtomicBool::new(false));
        let revoked_flag = revoked_once.clone();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            move |_, _| {
                if !revoked_flag.swap(true, Ordering::AcqRel) {
                    let _ = store_for_hook.revoke_purpose(rev_for_hook, Purpose::Peon);
                }
            },
        )
        .await;
        assert_eq!(server.hits(), hits_before_blocked + 2);
        assert!(revoked_once.load(Ordering::Acquire));
        let diag = state.peon.diagnostic_snapshot_for_tests(sid).unwrap();
        assert_eq!(diag.scheduler_state, PeonSchedulerState::Blocked);
        assert_eq!(diag.reason.as_deref(), Some("privacy_discarded_after_send"));
        assert!(diag.error_summary.is_none());
        assert_eq!(diag.last_successful_inference_at, prior_last_success);
        let session_summary = state
            .sessions
            .lock()
            .unwrap()
            .get(sid)
            .and_then(|h| h.info.summary.clone());
        assert_eq!(session_summary.as_deref(), Some("Previous summary"));
        state.peon.last_output.write().unwrap().remove(sid);

        // 5b. Live peon_runtime InputLabel (title inference) blocked, admitted, and post-send discard.
        let sid_title = "sess-peon-title-live";
        insert_test_session(&state, sid_title, "active", &[]);
        state.peon.last_output.write().unwrap().remove(sid_title);
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(sid_title).unwrap().info.label = "New session".into();
        }
        let queue_input_label = |session_id: &str, text: &str| {
            state.peon.label_hint.write().unwrap().insert(
                session_id.to_string(),
                crate::LabelHint {
                    text: text.to_string(),
                    epoch: 0,
                    from_initial_prompt: false,
                    context: Vec::new(),
                },
            );
            state
                .peon
                .label_pending
                .write()
                .unwrap()
                .insert(session_id.to_string());
        };
        queue_input_label(sid_title, "refactor auth middleware");
        let hits_before_title_blocked = server.hits();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_title_blocked);
        let title_diag = state.peon.diagnostic_snapshot_for_tests(sid_title).unwrap();
        assert_eq!(title_diag.scheduler_state, PeonSchedulerState::Blocked);
        assert_eq!(
            title_diag.reason.as_deref(),
            Some("privacy_awaiting_acknowledgement")
        );
        assert_eq!(title_diag.attempt_count, Some(1));
        assert_eq!(
            state.sessions.lock().unwrap().get(sid_title).unwrap().info.label,
            "New session"
        );
        // Privacy block preserves the still-current title hint and pending flag,
        // and subsequent ticks during backoff do not re-trigger blocked dispatches.
        assert!(state.peon.label_hint.read().unwrap().contains_key(sid_title));
        assert!(state.peon.label_pending.read().unwrap().contains(sid_title));
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_title_blocked);
        let title_diag_backoff = state.peon.diagnostic_snapshot_for_tests(sid_title).unwrap();
        assert_eq!(title_diag_backoff.scheduler_state, PeonSchedulerState::Blocked);
        assert_eq!(title_diag_backoff.attempt_count, Some(1));

        // Approving Peon and clearing backoff runs the preserved title request
        // automatically without requiring new user input.
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, binding.clone()).unwrap();
        state.peon.clear_privacy_blocked_backoff();
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(server.hits(), hits_before_title_blocked + 1);
        assert_eq!(
            state.sessions.lock().unwrap().get(sid_title).unwrap().info.label,
            "Refactored auth middleware"
        );

        let rev = store.inspect().unwrap().revision;
        let _ = store.revoke_purpose(rev, Purpose::Peon).unwrap();

        // 6. Final scan blocked (no grant) -> 0 hits, session still ends cleanly with deterministic fallback.
        let end_blocked_id = "sess-final-blocked";
        let gen_blocked = insert_test_session(&state, end_blocked_id, "ending", &["done"]);
        let hits_before_end_blocked = server.hits();
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            end_blocked_id.into(),
            gen_blocked,
            "ended".into(),
        )
        .await;
        assert_eq!(server.hits(), hits_before_end_blocked);
        let ended_status = state
            .sessions
            .lock()
            .unwrap()
            .get(end_blocked_id)
            .map(|h| h.info.lifecycle_phase.clone());
        assert_eq!(ended_status.as_deref(), Some("ended"));

        // 7. Final scan admitted -> 1 hit, persists inferred summary cleanly.
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, binding.clone()).unwrap();
        let end_ok_id = "sess-final-admitted";
        let gen_ok = insert_test_session(&state, end_ok_id, "ending", &["all green"]);
        let hits_before_end_ok = server.hits();
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            end_ok_id.into(),
            gen_ok,
            "ended".into(),
        )
        .await;
        assert_eq!(server.hits(), hits_before_end_ok + 1);
        let persisted_meta = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.read_session(end_ok_id).unwrap()
        };
        assert_eq!(persisted_meta.lifecycle_phase, "ended");
        assert_eq!(persisted_meta.provider_id.as_deref(), Some("ollama"));
        let snapshot = persisted_meta.final_observed_status_snapshot.unwrap();
        assert_eq!(snapshot.source, "peon");
        assert_eq!(snapshot.value.as_deref(), Some("working"));

        // 7b. JSON FinalScan scheduling-gap revocation: revoke between persist_final_peon_scan
        // and EndingPersistence::complete_guarded -> retained receipt discards stale inferred snapshot.
        let end_gap_id = "sess-final-json-gap";
        let gen_gap = insert_test_session(&state, end_gap_id, "ending", &["all green"]);
        let hits_before_gap = server.hits();
        let mut pause = crate::session_application::ending_completion::testing::hold(
            &state,
            crate::session_application::ending_completion::testing::Stage::BeforeHistory,
        );
        let gap_handle = tokio::spawn(crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            end_gap_id.into(),
            gen_gap,
            "ended".into(),
        ));
        pause.entered().await;
        let rev = store.inspect().unwrap().revision;
        let _ = store.revoke_purpose(rev, Purpose::Peon).unwrap();
        drop(pause);
        gap_handle.await.unwrap();
        assert_eq!(server.hits(), hits_before_gap + 1);
        let gap_meta = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.read_session(end_gap_id).unwrap()
        };
        assert_eq!(gap_meta.lifecycle_phase, "ended");
        assert_ne!(
            gap_meta
                .final_observed_status_snapshot
                .as_ref()
                .map(|s| s.source.as_str()),
            Some("peon")
        );

        // 8. In-flight revocation (server revokes grant before replying) discards both InputLabel and FinalScan (JSON + SQL).
        let store_revoke_in_flight = store.clone();
        let revocations_done = Arc::new(AtomicUsize::new(0));
        let revocations_done_cb = revocations_done.clone();
        let in_flight_server = LoopbackOllama::start(
            r#"{"observedStatus":"done","summary":"Stale final summary","confidence":0.9}"#.into(),
            Some(Arc::new(move |_| {
                // Allow the client's send poll to park on TCP read (releasing `.lock`),
                // then retry transient `Unavailable` lock contention on both `inspect`
                // and `revoke_purpose` so Windows non-blocking `try_lock_exclusive`
                // cannot flake during the simulated concurrent revocation.
                thread::sleep(Duration::from_millis(25));
                revoke_peon_with_lock_retry(&store_revoke_in_flight, Duration::from_secs(5));
                revocations_done_cb.fetch_add(1, Ordering::AcqRel);
            })),
        );
        let wait_revocations_done = |expected: usize| {
            let started = std::time::Instant::now();
            while revocations_done.load(Ordering::Acquire) < expected {
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "timed out waiting for in-flight revocation #{expected} to release store lock"
                );
                thread::sleep(Duration::from_millis(5));
            }
        };
        configure_ollama(&state, &in_flight_server.origin, "qwen-peon", true);
        let route_in_flight = PreparedPeonRoute::capture(&state).unwrap();
        let binding_in_flight = route_in_flight.binding().unwrap();

        // 8a. Live InputLabel post-send discard.
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, binding_in_flight.clone()).unwrap();
        state.peon.clear_privacy_blocked_backoff();
        let sid_title_discard = "sess-peon-title-discard";
        insert_test_session(&state, sid_title_discard, "active", &[]);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .remove(sid_title_discard);
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(sid_title_discard).unwrap().info.label = "New session".into();
        }
        queue_input_label(sid_title_discard, "stale title prompt");
        crate::runtime::peon_runtime::run_single_peon_pass_for_tests(
            state.clone(),
            |_, _| {},
        )
        .await;
        assert_eq!(in_flight_server.hits(), 1);
        let title_discard_diag = state
            .peon
            .diagnostic_snapshot_for_tests(sid_title_discard)
            .unwrap();
        assert_eq!(
            title_discard_diag.scheduler_state,
            PeonSchedulerState::Blocked
        );
        assert_eq!(
            title_discard_diag.reason.as_deref(),
            Some("privacy_discarded_after_send")
        );
        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get(sid_title_discard)
                .unwrap()
                .info
                .label,
            "New session"
        );
        // Post-send discard preserves the hint for future authorization; remove it
        // before later tests so step 9 targets only the stalled session.
        assert!(state
            .peon
            .label_hint
            .read()
            .unwrap()
            .contains_key(sid_title_discard));
        state
            .peon
            .label_hint
            .write()
            .unwrap()
            .remove(sid_title_discard);
        state
            .peon
            .label_pending
            .write()
            .unwrap()
            .remove(sid_title_discard);

        // 8b. JSON FinalScan post-send discard.
        // Wait for the server thread's 8a revocation to finish and drop `.lock`
        // (Windows uses non-blocking `try_lock_exclusive` in `Owner::acquire`).
        wait_revocations_done(1);
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, binding_in_flight.clone()).unwrap();
        let end_discard_id = "sess-final-discarded";
        let gen_discard = insert_test_session(&state, end_discard_id, "ending", &["finishing"]);
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            end_discard_id.into(),
            gen_discard,
            "ended".into(),
        )
        .await;
        assert_eq!(in_flight_server.hits(), 2);
        let discarded_meta = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .read_session(end_discard_id)
                .unwrap()
        };
        assert_eq!(discarded_meta.lifecycle_phase, "ended");
        assert!(discarded_meta.provider_id.is_none());
        assert_ne!(
            discarded_meta
                .final_observed_status_snapshot
                .as_ref()
                .map(|s| s.source.as_str()),
            Some("peon")
        );
        wait_revocations_done(2);

        // 8c. SQL FinalScan blocked + post-send discard.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            use crate::session_application::sql_writes::{
                lifecycle::LifecycleWrite, SessionWrites,
            };
            use crate::session_store::SessionStore;

            let (meta_root, ws_path_str) = {
                let mut ws = state.workspace.lock().unwrap();
                let current = ws.as_mut().unwrap();
                current.lease = Some(Arc::new(
                    crate::workspace_runtime::WorkspaceLease::acquire(
                        &current.metadata.root_path(),
                    )
                    .unwrap(),
                ));
                (
                    current.metadata.root_path(),
                    current.path.to_string_lossy().into_owned(),
                )
            };
            let sql_store = Arc::new(
                SessionStore::initialize(meta_root, ws_path_str.clone())
                    .await
                    .unwrap(),
            );
            let writes = SessionWrites::bind(state.clone(), sql_store.clone()).unwrap();

            let seed_sql_ending = |session_id: &str| {
                let gen = insert_test_session(&state, session_id, "active", &["sql output"]);
                let identity = state.sessions.lock().unwrap()[session_id]
                    .runtime
                    .identity();
                let meta = {
                    let ws = state.workspace.lock().unwrap();
                    ws.as_ref()
                        .unwrap()
                        .metadata
                        .read_session(session_id)
                        .unwrap()
                };
                (gen, identity, meta)
            };

            // Blocked SQL final scan (currently revoked from 8b) -> 0 hits, ends cleanly without provider context.
            let sql_blocked_id = "sess-sql-final-blocked";
            let (gen_sql_blocked, id_sql_blocked, meta_sql_blocked) =
                seed_sql_ending(sql_blocked_id);
            sql_store
                .create(serde_json::to_value(meta_sql_blocked).unwrap())
                .await
                .unwrap();
            writes
                .lifecycle(
                    sql_blocked_id.into(),
                    id_sql_blocked,
                    LifecycleWrite::Transition {
                        status: "killed".into(),
                    },
                )
                .await
                .unwrap();
            let hits_before_sql_blocked = in_flight_server.hits();
            let completed = crate::runtime::terminal_runtime::finalize_session_ending_sql(
                state.clone(),
                writes.clone(),
                sql_blocked_id.into(),
                gen_sql_blocked,
                "ended".into(),
            )
            .await
            .unwrap();
            assert!(matches!(
                completed,
                crate::runtime::terminal_runtime::final_scan::FinalScanCompletion::Sql(Ok(_))
            ));
            assert_eq!(in_flight_server.hits(), hits_before_sql_blocked);
            let rec = sql_store.get(sql_blocked_id.into()).await.unwrap().unwrap();
            assert!(rec["modelProviderId"].is_null());

            // Post-send revoked SQL final scan -> 1 hit, discarded before provider/evidence/history persistence.
            let rev = store.inspect().unwrap().revision;
            let _ = store.approve(rev, binding_in_flight.clone()).unwrap();
            let sql_discard_id = "sess-sql-final-discard";
            let (gen_sql_discard, id_sql_discard, meta_sql_discard) =
                seed_sql_ending(sql_discard_id);
            sql_store
                .create(serde_json::to_value(meta_sql_discard).unwrap())
                .await
                .unwrap();
            writes
                .lifecycle(
                    sql_discard_id.into(),
                    id_sql_discard,
                    LifecycleWrite::Transition {
                        status: "killed".into(),
                    },
                )
                .await
                .unwrap();
            let completed = crate::runtime::terminal_runtime::finalize_session_ending_sql(
                state.clone(),
                writes,
                sql_discard_id.into(),
                gen_sql_discard,
                "ended".into(),
            )
            .await
            .unwrap();
            assert!(matches!(
                completed,
                crate::runtime::terminal_runtime::final_scan::FinalScanCompletion::Sql(Ok(_))
            ));
            assert_eq!(in_flight_server.hits(), hits_before_sql_blocked + 1);
            let rec = sql_store.get(sql_discard_id.into()).await.unwrap().unwrap();
            assert!(rec["modelProviderId"].is_null());
            assert_ne!(
                rec["finalObservedStatusSnapshot"]["source"].as_str(),
                Some("peon")
            );
            wait_revocations_done(3);
            sql_store.close().await.unwrap();
        }

        // 9. Shutdown cancellation stops an in-flight stalled Ollama call promptly (well below drain/inference timeouts).
        let stalled_received = Arc::new(AtomicBool::new(false));
        let stalled_received_cb = stalled_received.clone();
        let stalled_server = LoopbackOllama::start(
            r#"{"observedStatus":"working","summary":"Never finishes","confidence":0.9}"#.into(),
            Some(Arc::new(move |stop| {
                stalled_received_cb.store(true, Ordering::Release);
                while !stop.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(10));
                }
            })),
        );
        configure_ollama(&state, &stalled_server.origin, "qwen-peon", true);
        let stalled_route = PreparedPeonRoute::capture(&state).unwrap();
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, stalled_route.binding().unwrap()).unwrap();
        state.peon.clear_privacy_blocked_backoff();
        // Clear other sessions so the peon loop targets only our stalled session.
        state.sessions.lock().unwrap().clear();
        state.peon.last_output.write().unwrap().clear();
        insert_test_session(&state, "sess-stalled-shutdown", "active", &["stalled line"]);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let loop_handle = tokio::spawn(crate::runtime::peon_runtime::peon_loop_for_test(
            state.clone(),
            shutdown_rx,
        ));
        let wait_started = std::time::Instant::now();
        while !stalled_received.load(Ordering::Acquire) {
            assert!(
                wait_started.elapsed() < Duration::from_secs(5),
                "peon loop did not dispatch stalled Ollama request in time"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let shutdown_started = std::time::Instant::now();
        let _ = shutdown_tx.send(());
        tokio::time::timeout(Duration::from_secs(2), loop_handle)
            .await
            .expect("peon loop shutdown must not hang on stalled Ollama")
            .unwrap();
        assert!(
            shutdown_started.elapsed() < Duration::from_millis(800),
            "expected prompt cancellation of stalled Ollama request, took {:?}",
            shutdown_started.elapsed()
        );
        drop(stalled_server);
    });
}

fn inspect_with_lock_retry(store: &Store, deadline: std::time::Instant) -> super::Snapshot {
    loop {
        match store.inspect() {
            Ok(snap) => return snap,
            Err(super::Error::Unavailable) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("unexpected inspect error during revocation: {err:?}"),
        }
    }
}

fn revoke_peon_revision_with_lock_retry(
    store: &Store,
    mut expected: Option<super::Revision>,
    deadline: std::time::Instant,
) {
    loop {
        match store.revoke_purpose(expected, Purpose::Peon) {
            Ok(_) => return,
            Err(super::Error::Unavailable) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(super::Error::Conflict) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
                expected = inspect_with_lock_retry(store, deadline).revision;
            }
            Err(err) => panic!("in-flight Peon revocation must succeed: {err:?}"),
        }
    }
}

fn revoke_peon_with_lock_retry(store: &Store, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    let snap = inspect_with_lock_retry(store, deadline);
    revoke_peon_revision_with_lock_retry(store, snap.revision, deadline);
}

#[test]
fn in_flight_revocation_helper_retries_past_transient_store_lock_contention() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::new(temp.path().to_path_buf()));
    let binding = super::Binding {
        purpose: Purpose::Peon,
        workspace: super::WorkspaceScope {
            canonical_path: temp.path().to_string_lossy().into_owned(),
            directory_fingerprint: "a".repeat(64),
        },
        provider: "ollama".into(),
        model: "qwen-peon".into(),
        endpoint: Some("http://127.0.0.1:11434".into()),
        transport_fingerprint: "b".repeat(64),
        execution: super::Execution::Unknown,
        context: super::Context::PeonTerminal,
        exclusions: Vec::new(),
        disclosure_version: 1,
    };
    let approved = store.approve(None, binding.clone()).unwrap();
    let grant = store.capture(&binding).unwrap().unwrap();
    let expected = approved.revision;
    assert!(expected.is_some());

    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let holder_store = store.clone();
    let holder_binding = binding.clone();
    let holder = thread::spawn(move || {
        let admitted = holder_store
            .with_admission(&holder_binding, grant, || {
                locked_tx.send(()).unwrap();
                // Exceed Unix's 100ms lock wait so both Unix and Windows exercise `Unavailable`
                // directly on `revoke_purpose` after `inspect` has already succeeded.
                thread::sleep(Duration::from_millis(180));
            })
            .unwrap();
        assert!(admitted.is_some());
    });
    locked_rx.recv().unwrap();

    revoke_peon_revision_with_lock_retry(
        &store,
        expected,
        std::time::Instant::now() + Duration::from_secs(2),
    );
    holder.join().unwrap();

    assert!(!store.locally_denied());
    assert_eq!(store.capture(&binding), Ok(None));
}

fn write_peon_cli_script(
    dir: &Path,
    name: &str,
    hits_file: &Path,
    started_file: Option<&Path>,
    release_file: Option<&Path>,
    response_json: &str,
) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        let mut script = String::from("#!/bin/sh\n");
        script.push_str(&format!("printf 'hit\\n' >> '{}'\n", hits_file.display()));
        // Both fixtures declare stdin transport. Keep the invocation receipt
        // before the drain, but never reply or exit before the prompt is read.
        script.push_str("/bin/cat >/dev/null || exit 1\n");
        if let Some(started) = started_file {
            script.push_str(&format!("touch '{}'\n", started.display()));
        }
        if let Some(release) = release_file {
            script.push_str(&format!(
                "i=0\nwhile [ ! -f '{}' ] && [ $i -lt 200 ]; do sleep 0.02; i=$((i+1)); done\n",
                release.display()
            ));
        }
        script.push_str(&format!("printf '%s\\n' '{}'\n", response_json));
        std::fs::write(&path, script).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }
    #[cfg(windows)]
    {
        let path = dir.join(format!("{name}.cmd"));
        let mut script = String::from("@echo off\r\n");
        script.push_str(&format!("echo hit>>\"{}\"\r\n", hits_file.display()));
        // FINDSTR consumes the textual stdin stream through EOF without an
        // interactive pager. Exit code 1 is also valid for an empty stream.
        script.push_str(
            "\"%SystemRoot%\\System32\\findstr.exe\" /r \"^\" >nul\r\nif errorlevel 2 exit /b 1\r\n",
        );
        if let Some(started) = started_file {
            script.push_str(&format!("type nul>\"{}\"\r\n", started.display()));
        }
        if let Some(release) = release_file {
            script.push_str(&format!(
                "set /a i=0\r\n:waitloop\r\nif exist \"{}\" goto donewait\r\nif %i% GEQ 200 goto donewait\r\nping -n 2 -w 50 127.0.0.1 >nul\r\nset /a i+=1\r\ngoto waitloop\r\n:donewait\r\n",
                release.display()
            ));
        }
        script.push_str(&format!("echo {}\r\n", response_json));
        std::fs::write(&path, script).unwrap();
        path
    }
}

fn read_hit_count(hits_file: &Path) -> usize {
    std::fs::read_to_string(hits_file)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

#[test]
fn peon_cli_fixture_consumes_stdin_before_replying() {
    let temp = tempfile::tempdir().unwrap();
    let hits = temp.path().join("hits");
    let response = r#"{"observedStatus":"idle","confidence":0.95}"#;
    let script = write_peon_cli_script(temp.path(), "stdin-peer", &hits, None, None, response);
    let state = crate::test_support::test_app_state_with_workspace(temp.path());

    // The synthetic transport control intentionally exceeds a pipe's buffering
    // capacity: a peer that exits without reading its input cannot succeed just
    // because the parent's writer happened to run first. Production prompts
    // retain their existing limits.
    let prompt = "synthetic fixture input\n".repeat(100_000);
    let control = crate::providers::InferenceControl::new(
        std::time::Instant::now() + Duration::from_secs(5),
        Arc::new(AtomicBool::new(false)),
    );
    let mut command = Command::new(script);
    command.env_clear();
    #[cfg(windows)]
    command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    let result = state.providers.run_peon_cli_guarded(
        "fixture",
        &mut command,
        &prompt,
        5,
        Some(&control),
        &mut |spawn| Some(spawn()),
    );
    assert_eq!(read_hit_count(&hits), 1);
    assert!(result.success, "synthetic peer did not accept full stdin");
    assert_eq!(result.stdout.trim(), response);
}

#[test]
fn peon_cli_disclosure_approval_and_live_admission_across_title_output_and_final_scan() {
    use crate::http::harness_handlers::{create_harness, list_harnesses};
    use axum::{
        body::{to_bytes, Body},
        extract::State,
        http::{Request, StatusCode},
        response::IntoResponse,
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity);
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
    }
    let store_dir = temp.path().join("privacy-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let store = Arc::new(Store::new(store_dir));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let hits_file = temp.path().join("cli-hits.log");
    let response_json =
        r#"{"observedStatus":"working","summary":"CLI admitted summary","confidence":0.9}"#;
    let script_path = write_peon_cli_script(
        temp.path(),
        "fake-peon-cli",
        &hits_file,
        None,
        None,
        response_json,
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let list_resp = list_harnesses(State(state.clone())).await.into_response();
        let list_bytes = to_bytes(list_resp.into_body(), usize::MAX).await.unwrap();
        let doc_rev: Value =
            serde_json::from_slice::<Value>(&list_bytes).unwrap()["documentRevision"].clone();

        let create_body = serde_json::to_vec(&json!({
            "expectedRevision": doc_rev,
            "definition": {
                "id": "cli-peon",
                "name": "CLI Peon",
                "launch": {
                    "kind": "command-template",
                    "command": script_path.to_str().unwrap(),
                    "args": [],
                    "modelPrefix": null
                },
                "peon": {
                    "commandOverride": script_path.to_str().unwrap(),
                    "args": [],
                    "supportsModel": true,
                    "modelArgTemplate": "--model={model}",
                    "timeoutSecs": 15,
                    "promptTransport": "stdin"
                }
            }
        }))
        .unwrap();
        let created = create_harness(State(state.clone()), axum::body::Bytes::from(create_body))
            .await
            .into_response();
        assert_eq!(created.status(), StatusCode::CREATED);

        let applied = PeonAppliedState {
            provider: Some("cli-peon".into()),
            model: Some("cli-model-1".into()),
            reasoning_effort: None,
            ollama_base_url: None,
            applied_at: Some("2026-12-07T00:00:00Z".into()),
            connection_revision: 1,
        };
        let status = state.providers.apply_settings(ProviderSettingsPayload {
            revision: 1,
            peon_selection: Some(PeonSelection {
                provider: "cli-peon".into(),
                model: "cli-model-1".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            providers: vec![ProviderSettingsEntry {
                id: "cli-peon".into(),
                enabled: true,
                fallback_order: 0,
                model: Some("cli-model-1".into()),
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            }],
            ..Default::default()
        });
        assert!(status.last_apply_error.is_none());
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());

        // 1. Before approval: disclosure preview works with endpoint: null, and live dispatch blocks with 0 spawns.
        let _token = crate::test_support::open_plan_token::set("peon-cli-test-token").await;
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let preview_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/settings/privacy/peon-disclosure")
                    .header("x-orkworks-open-plan-token", "peon-cli-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(preview_resp.status(), StatusCode::OK);
        let preview_bytes = to_bytes(preview_resp.into_body(), 64 * 1024).await.unwrap();
        let preview: Value = serde_json::from_slice(&preview_bytes).unwrap();
        assert_eq!(preview["provider"], "cli-peon");
        assert_eq!(preview["model"], "cli-model-1");
        assert_eq!(preview["endpoint"], Value::Null);
        assert_eq!(preview["execution"], "unknown");
        assert_eq!(preview["dispatchIntegration"], "active");

        let blocked_title = run_peon_title_for_caller(
            &state,
            "Fix bug",
            &["line 1".into()],
            applied.clone(),
            None,
            || true,
        );
        assert_eq!(
            blocked_title.blocked,
            Some(PeonPrivacyBlockReason::AwaitingAcknowledgement)
        );
        assert_eq!(
            blocked_title.run_result.attempts[0].outcome,
            AttemptOutcome::BlockedPrivacy
        );
        assert_eq!(blocked_title.run_result.attempts[0].provider_id, "cli-peon");
        assert_eq!(read_hit_count(&hits_file), 0);

        let blocked_output = run_peon_output_for_caller(
            &state,
            &["output line".into()],
            applied.clone(),
            None,
            None,
            || true,
        );
        assert_eq!(
            blocked_output.blocked,
            Some(PeonPrivacyBlockReason::AwaitingAcknowledgement)
        );
        assert_eq!(read_hit_count(&hits_file), 0);

        // 2. Two-step reviewed-disclosure approval persists exact CLI Peon grant with endpoint: null.
        let review_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/settings/privacy/peon-disclosure/review")
                    .header("x-orkworks-open-plan-token", "peon-cli-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(review_resp.status(), StatusCode::OK);
        let review_bytes = to_bytes(review_resp.into_body(), 64 * 1024).await.unwrap();
        let review: Value = serde_json::from_slice(&review_bytes).unwrap();
        assert_eq!(review["provider"], "cli-peon");
        assert_eq!(review["endpoint"], Value::Null);

        let approve_body = serde_json::to_vec(&json!({
            "action": "approvePeon",
            "expectedRevision": review["expectedRevision"],
            "reviewToken": review["reviewToken"],
        }))
        .unwrap();
        let approve_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/settings/privacy/authority")
                    .header("content-type", "application/json")
                    .header("x-orkworks-open-plan-token", "peon-cli-test-token")
                    .body(Body::from(approve_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(approve_resp.status(), StatusCode::OK);

        // 3. After approval: title and output both spawn the real CLI executable and return a valid admission receipt.
        let admitted_title = run_peon_title_for_caller(
            &state,
            "Fix bug",
            &["line 1".into()],
            applied.clone(),
            None,
            || true,
        );
        assert_eq!(admitted_title.blocked, None);
        assert_eq!(
            admitted_title
                .run_result
                .inference
                .as_ref()
                .and_then(|inf| inf.summary.as_deref()),
            Some("CLI admitted summary")
        );
        assert!(admitted_title
            .admission
            .as_ref()
            .unwrap()
            .revalidate_for_publication(&state)
            .is_ok());
        assert_eq!(read_hit_count(&hits_file), 1);

        let output_rows = vec!["output line".into()];
        let admitted_output =
            run_peon_output_for_capture(&state, &output_rows, applied.clone(), None, None, || true);
        assert_eq!(admitted_output.blocked, None);
        assert_eq!(
            admitted_output
                .run_result
                .inference
                .as_ref()
                .and_then(|inf| inf.summary.as_deref()),
            Some("CLI admitted summary")
        );
        assert!(admitted_output
            .admission
            .as_ref()
            .unwrap()
            .revalidate_for_publication(&state)
            .is_ok());
        assert!(admitted_title
            .capture_output(&state, &output_rows, || true)
            .is_none());
        let proof = admitted_output
            .capture_output(&state, &output_rows, || true)
            .unwrap();
        use sha2::{Digest, Sha256};
        let expected: [u8; 32] =
            Sha256::digest(crate::peon::build_prompt(&output_rows).as_bytes()).into();
        assert_eq!(proof.prompt_sha256, expected);
        assert!(
            proof.candidates.is_empty(),
            "an empty parsed candidate array is a successful capture"
        );
        assert_eq!(read_hit_count(&hits_file), 2);

        // 4. Revoking the grant blocks before process spawn (0 new spawns).
        let snap = store.inspect().unwrap();
        store.revoke_purpose(snap.revision, Purpose::Peon).unwrap();
        assert!(admitted_output
            .capture_output(&state, &output_rows, || true)
            .is_none());
        let after_revoke = run_peon_output_for_caller(
            &state,
            &["after revoke".into()],
            applied.clone(),
            None,
            None,
            || true,
        );
        assert_eq!(
            after_revoke.blocked,
            Some(PeonPrivacyBlockReason::AwaitingAcknowledgement)
        );
        assert_eq!(read_hit_count(&hits_file), 2);

        // 5. In-flight revocation while CLI child is running discards the result with DiscardedAfterSend.
        let started_file = temp.path().join("cli-started");
        let release_file = temp.path().join("cli-release");
        let _ = write_peon_cli_script(
            temp.path(),
            "fake-peon-cli",
            &hits_file,
            Some(&started_file),
            Some(&release_file),
            response_json,
        );
        let route_now = PreparedPeonRoute::capture(&state).unwrap();
        let rev_now = store.inspect().unwrap().revision;
        let _ = store
            .approve(rev_now, route_now.binding().unwrap())
            .unwrap();

        let revoker_store = store.clone();
        let revoker_started = started_file.clone();
        let revoker_release = release_file.clone();
        let revoker = thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !revoker_started.exists() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "CLI child did not start"
                );
                thread::sleep(Duration::from_millis(10));
            }
            revoke_peon_with_lock_retry(&revoker_store, Duration::from_secs(2));
            std::fs::write(&revoker_release, b"go").unwrap();
        });
        let discarded = run_peon_output_for_caller(
            &state,
            &["in flight".into()],
            applied.clone(),
            None,
            None,
            || true,
        );
        revoker.join().unwrap();
        assert_eq!(
            discarded.blocked,
            Some(PeonPrivacyBlockReason::DiscardedAfterSend)
        );
        assert!(discarded.run_result.inference.is_none());
        assert_eq!(read_hit_count(&hits_file), 3);

        // 6. Removing the CLI executable invalidates route capture and blocks with 0 additional spawns.
        std::fs::remove_file(&script_path).unwrap();
        assert!(PreparedPeonRoute::capture(&state).is_err());
        let missing_exec = run_peon_output_for_caller(
            &state,
            &["missing exec".into()],
            applied,
            None,
            None,
            || true,
        );
        assert_eq!(
            missing_exec.blocked,
            Some(PeonPrivacyBlockReason::ChangedRouteOrScope)
        );
        assert_eq!(read_hit_count(&hits_file), 3);
    });
}

#[test]
fn peon_cli_default_model_fingerprint_isolation_and_final_scan_admission() {
    use crate::http::harness_handlers::{list_harnesses, update_harness};
    use axum::{
        body::to_bytes,
        extract::{Path as AxumPath, State},
        http::StatusCode,
        response::IntoResponse,
    };
    use serde_json::{json, Value};

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity);
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
    }
    let store_dir = temp.path().join("privacy-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let store = Arc::new(Store::new(store_dir));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let hits_file = temp.path().join("cli-final-hits.log");
    let response_json =
        r#"{"observedStatus":"idle","summary":"Final CLI summary","confidence":0.95}"#;
    let script_path = write_peon_cli_script(
        temp.path(),
        "fake-codex-peon",
        &hits_file,
        None,
        None,
        response_json,
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let list_resp = list_harnesses(State(state.clone())).await.into_response();
        let list_bytes = to_bytes(list_resp.into_body(), usize::MAX).await.unwrap();
        let doc_rev: Value =
            serde_json::from_slice::<Value>(&list_bytes).unwrap()["documentRevision"].clone();

        // Override built-in `codex` Peon command to point at our disposable script so
        // empty Codex default model vs literal `"provider-default"` are tested through real normalization.
        let patch_body = serde_json::to_vec(&json!({
            "kind": "BuiltinPatch",
            "expectedRevision": doc_rev,
            "patch": {
                "peon": {
                    "commandOverride": script_path.to_str().unwrap(),
                    "args": []
                }
            }
        }))
        .unwrap();
        let updated = update_harness(
            State(state.clone()),
            AxumPath("codex".into()),
            axum::body::Bytes::from(patch_body),
        )
        .await
        .into_response();
        assert_eq!(updated.status(), StatusCode::OK);

        let configure_codex = |model: &str, effort: Option<&str>, rev: u64| {
            let applied = PeonAppliedState {
                provider: Some("codex".into()),
                model: (!model.is_empty()).then(|| model.to_string()),
                reasoning_effort: effort.map(str::to_owned),
                ollama_base_url: None,
                applied_at: Some("2026-12-07T00:00:00Z".into()),
                connection_revision: rev,
            };
            let status = state.providers.apply_settings(ProviderSettingsPayload {
                revision: rev,
                peon_selection: Some(PeonSelection {
                    provider: "codex".into(),
                    model: model.into(),
                    reasoning_effort: effort.map(str::to_owned),
                    ollama_base_url: None,
                }),
                providers: vec![ProviderSettingsEntry {
                    id: "codex".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: (!model.is_empty()).then(|| model.to_string()),
                    default_state: ProviderCapacityState::Healthy,
                    override_state: None,
                }],
                ..Default::default()
            });
            assert!(status.last_apply_error.is_none());
            state.providers.set_peon_applied_for_privacy_tests(applied);
        };

        configure_codex("", None, 1);
        let default_route = PreparedPeonRoute::capture(&state).unwrap();
        assert_eq!(default_route.provider(), "codex");
        assert_eq!(default_route.model(), "provider-default");
        assert_eq!(default_route.endpoint(), None);

        configure_codex("provider-default", None, 2);
        let literal_route = PreparedPeonRoute::capture(&state).unwrap();
        assert_eq!(literal_route.model(), "provider-default");
        assert_ne!(
            default_route.transport_fingerprint(),
            literal_route.transport_fingerprint(),
            "empty default model and explicit literal 'provider-default' must not share a grant fingerprint"
        );

        configure_codex("provider-default", Some("low"), 3);
        let effort_route = PreparedPeonRoute::capture(&state).unwrap();
        assert_ne!(
            literal_route.transport_fingerprint(),
            effort_route.transport_fingerprint(),
            "different reasoning_effort must not share a grant fingerprint"
        );

        // Final ending scan blocks before approval (0 spawns, session still finalizes cleanly).
        configure_codex("provider-default", None, 4);
        let blocked_id = "sess-cli-final-blocked";
        let gen_blocked = insert_test_session(&state, blocked_id, "ending", &["done"]);
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            blocked_id.into(),
            gen_blocked,
            "ended".into(),
        )
        .await;
        assert_eq!(read_hit_count(&hits_file), 0);
        let blocked_meta = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .read_session(blocked_id)
                .unwrap()
        };
        assert_eq!(blocked_meta.lifecycle_phase, "ended");
        assert!(blocked_meta.provider_id.is_none());

        // Approving the empty-model grant must NOT authorize the explicit literal route.
        let rev = store.inspect().unwrap().revision;
        let _ = store
            .approve(rev, default_route.binding().unwrap())
            .unwrap();
        let wrong_grant_id = "sess-cli-final-wrong-grant";
        let gen_wrong = insert_test_session(&state, wrong_grant_id, "ending", &["done"]);
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            wrong_grant_id.into(),
            gen_wrong,
            "ended".into(),
        )
        .await;
        assert_eq!(read_hit_count(&hits_file), 0);

        // Approve the matching literal route -> final scan dispatches and persists Peon snapshot.
        let rev2 = store.inspect().unwrap().revision;
        let _ = store
            .approve(rev2, literal_route.binding().unwrap())
            .unwrap();
        let ok_id = "sess-cli-final-admitted";
        let gen_ok = insert_test_session(&state, ok_id, "ending", &["done"]);
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            ok_id.into(),
            gen_ok,
            "ended".into(),
        )
        .await;
        assert_eq!(read_hit_count(&hits_file), 1);
        let ok_meta = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.read_session(ok_id).unwrap()
        };
        assert_eq!(ok_meta.lifecycle_phase, "ended");
        assert_eq!(ok_meta.provider_id.as_deref(), Some("codex"));
        assert_eq!(
            ok_meta
                .final_observed_status_snapshot
                .as_ref()
                .map(|s| s.source.as_str()),
            Some("peon")
        );

        // Pre-spawn deadline expiry must report Failed (not BlockedPrivacy) with 0 new spawns.
        let expired_control = crate::providers::InferenceControl::new(
            std::time::Instant::now() - Duration::from_secs(1),
            Arc::new(AtomicBool::new(false)),
        );
        let expired = run_peon_output_for_caller(
            &state,
            &["expired before launch".into()],
            state.providers.get_applied(),
            None,
            Some(expired_control),
            || true,
        );
        assert_eq!(expired.blocked, None);
        assert!(!expired.cancelled);
        assert_eq!(
            expired.run_result.attempts[0].outcome,
            AttemptOutcome::Failed
        );
        assert_eq!(read_hit_count(&hits_file), 1);

        // Reject relative multi-component command overrides (ambient CWD) and Unix non-executable files.
        let list_resp2 = list_harnesses(State(state.clone())).await.into_response();
        let list_bytes2 = to_bytes(list_resp2.into_body(), usize::MAX).await.unwrap();
        let doc_rev2: Value =
            serde_json::from_slice::<Value>(&list_bytes2).unwrap()["documentRevision"].clone();
        let rel_patch = serde_json::to_vec(&json!({
            "kind": "BuiltinPatch",
            "expectedRevision": doc_rev2,
            "patch": {
                "peon": {
                    "commandOverride": "./relative-peon-cli",
                    "args": []
                }
            }
        }))
        .unwrap();
        let rel_resp = update_harness(
            State(state.clone()),
            AxumPath("codex".into()),
            axum::body::Bytes::from(rel_patch),
        )
        .await
        .into_response();
        assert_eq!(rel_resp.status(), StatusCode::OK);
        assert!(PreparedPeonRoute::capture(&state).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let non_exec = temp.path().join("non-exec-peon");
            std::fs::write(&non_exec, "#!/bin/sh\necho ok\n").unwrap();
            let mut perms = std::fs::metadata(&non_exec).unwrap().permissions();
            perms.set_mode(0o644);
            std::fs::set_permissions(&non_exec, perms).unwrap();
            let list_resp3 = list_harnesses(State(state.clone())).await.into_response();
            let list_bytes3 = to_bytes(list_resp3.into_body(), usize::MAX).await.unwrap();
            let doc_rev3: Value =
                serde_json::from_slice::<Value>(&list_bytes3).unwrap()["documentRevision"].clone();
            let non_exec_patch = serde_json::to_vec(&json!({
                "kind": "BuiltinPatch",
                "expectedRevision": doc_rev3,
                "patch": {
                    "peon": {
                        "commandOverride": non_exec.to_str().unwrap(),
                        "args": []
                    }
                }
            }))
            .unwrap();
            let non_exec_resp = update_harness(
                State(state.clone()),
                AxumPath("codex".into()),
                axum::body::Bytes::from(non_exec_patch),
            )
            .await
            .into_response();
            assert_eq!(non_exec_resp.status(), StatusCode::OK);
            assert!(PreparedPeonRoute::capture(&state).is_err());
        }
    });
}

#[test]
fn peon_cli_argument_transport_places_effort_before_prompt_flag_even_without_model() {
    let (args, stdin) = crate::providers::build_peon_cli_args_and_stdin(
        crate::providers::PeonCliInvocation {
            default_args: &["-p".into()],
            model_arg_template: Some("--model={model}"),
            supports_model: false,
            prompt_transport: &crate::harness::definition::PromptTransport::Argument,
            reasoning_effort_args: &["--effort={effort}".into()],
            explicit_model: None,
            reasoning_effort: Some("low"),
        },
        "prompt text".into(),
    );
    assert_eq!(args, vec!["--effort=low", "-p", "prompt text"]);
    assert!(stdin.is_empty());
}

#[cfg(unix)]
#[test]
fn peon_cli_symlinked_dispatcher_preserves_argv0_and_invalidates_on_retarget() {
    use crate::http::harness_handlers::{create_harness, list_harnesses};
    use axum::{body::to_bytes, extract::State, http::StatusCode, response::IntoResponse};
    use serde_json::{json, Value};
    use std::os::unix::fs::{symlink, PermissionsExt};

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity);
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
    }
    let store_dir = temp.path().join("privacy-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let store = Arc::new(Store::new(store_dir));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());

    let hits_file = temp.path().join("shim-hits.log");
    let dispatcher = temp.path().join("mise-dispatcher");
    let alt_dispatcher = temp.path().join("other-dispatcher");
    let script = format!(
        "#!/bin/sh\nif [ \"$(basename \"$0\")\" != \"codex-shim\" ]; then\n  echo \"wrong argv0: $0\" >&2\n  exit 1\nfi\nprintf 'hit\\n' >> '{}'\nprintf '%s\\n' '{{\"observedStatus\":\"working\",\"summary\":\"Dispatched via shim\",\"confidence\":0.9}}'\n",
        hits_file.display()
    );
    for target in [&dispatcher, &alt_dispatcher] {
        std::fs::write(target, &script).unwrap();
        let mut perms = std::fs::metadata(target).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(target, perms).unwrap();
    }
    let shim_link = temp.path().join("codex-shim");
    symlink(&dispatcher, &shim_link).unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let list_resp = list_harnesses(State(state.clone())).await.into_response();
        let list_bytes = to_bytes(list_resp.into_body(), usize::MAX).await.unwrap();
        let doc_rev: Value =
            serde_json::from_slice::<Value>(&list_bytes).unwrap()["documentRevision"].clone();
        let create_body = serde_json::to_vec(&json!({
            "expectedRevision": doc_rev,
            "definition": {
                "id": "shim-peon",
                "name": "Shim Peon",
                "launch": {
                    "kind": "command-template",
                    "command": shim_link.to_str().unwrap(),
                    "args": [],
                    "modelPrefix": null
                },
                "peon": {
                    "commandOverride": shim_link.to_str().unwrap(),
                    "args": [],
                    "supportsModel": true,
                    "modelArgTemplate": "--model={model}",
                    "timeoutSecs": 15,
                    "promptTransport": "stdin"
                }
            }
        }))
        .unwrap();
        let created = create_harness(State(state.clone()), axum::body::Bytes::from(create_body))
            .await
            .into_response();
        assert_eq!(created.status(), StatusCode::CREATED);

        let applied = PeonAppliedState {
            provider: Some("shim-peon".into()),
            model: Some("shim-model".into()),
            reasoning_effort: None,
            ollama_base_url: None,
            applied_at: Some("2026-12-07T00:00:00Z".into()),
            connection_revision: 1,
        };
        let status = state.providers.apply_settings(ProviderSettingsPayload {
            revision: 1,
            peon_selection: Some(PeonSelection {
                provider: "shim-peon".into(),
                model: "shim-model".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            providers: vec![ProviderSettingsEntry {
                id: "shim-peon".into(),
                enabled: true,
                fallback_order: 0,
                model: Some("shim-model".into()),
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            }],
            ..Default::default()
        });
        assert!(status.last_apply_error.is_none());
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());

        let route = PreparedPeonRoute::capture(&state).unwrap();
        let rev = store.inspect().unwrap().revision;
        let _ = store.approve(rev, route.binding().unwrap()).unwrap();

        // Symlinked dispatcher sees argv[0] ending in `codex-shim` and succeeds.
        let ok = run_peon_output_for_caller(
            &state,
            &["shim line".into()],
            applied.clone(),
            None,
            None,
            || true,
        );
        assert_eq!(ok.blocked, None);
        assert_eq!(
            ok.run_result
                .inference
                .as_ref()
                .and_then(|inf| inf.summary.as_deref()),
            Some("Dispatched via shim")
        );
        assert_eq!(read_hit_count(&hits_file), 1);

        // Retargeting the symlink to a different canonical binary invalidates the approved grant.
        std::fs::remove_file(&shim_link).unwrap();
        symlink(&alt_dispatcher, &shim_link).unwrap();
        assert!(route.revalidate(&state).is_err());
        let blocked = run_peon_output_for_caller(
            &state,
            &["after retarget".into()],
            applied,
            None,
            None,
            || true,
        );
        assert_eq!(
            blocked.blocked,
            Some(PeonPrivacyBlockReason::ChangedRouteOrScope)
        );
        assert_eq!(read_hit_count(&hits_file), 1);
    });
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires supported Homebrew Codex first on PATH and public signed list, never starts a turn"]
fn verified_homebrew_review_for_peon() {
    check_homebrew_peon(
        "codex",
        "gpt-5.4",
        "canTrustCodexUpdates",
        "verifiedCodexVersion",
        "codexPolicy",
    )
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires Homebrew Claude Code and public catalog, never starts a turn"]
fn verified_homebrew_claude_peon() {
    check_homebrew_peon(
        "claude-code",
        "claude-sonnet-4-6",
        "canTrustClaudeUpdates",
        "verifiedClaudeVersion",
        "claudePolicy",
    )
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn check_homebrew_peon(provider: &str, model: &str, offer: &str, version: &str, policy: &str) {
    use crate::providers::PeonAppliedState;
    let temp = tempfile::tempdir().unwrap();
    let (state, store) = setup_adopted_state(temp.path(), "http://127.0.0.1:11434", "example");
    let applied = PeonAppliedState {
        provider: Some(provider.into()),
        model: Some(model.into()),
        reasoning_effort: None,
        ollama_base_url: None,
        applied_at: Some("2026-12-07T00:00:00Z".into()),
        connection_revision: 2,
    };
    let status = state.providers.apply_settings(ProviderSettingsPayload {
        revision: 2,
        peon_selection: Some(PeonSelection {
            provider: provider.into(),
            model: model.into(),
            reasoning_effort: None,
            ollama_base_url: None,
        }),
        providers: vec![ProviderSettingsEntry {
            id: provider.into(),
            enabled: true,
            fallback_order: 0,
            model: Some(model.into()),
            default_state: ProviderCapacityState::Healthy,
            override_state: None,
        }],
        ..Default::default()
    });
    assert!(status.last_apply_error.is_none());
    state
        .providers
        .set_peon_applied_for_privacy_tests(applied.clone());

    let exact = super::peon_route::prepare_peon_review(&state).unwrap();
    assert_eq!(exact[offer], true);
    let review = super::review_peon_policy(&state, Some(provider)).unwrap();
    assert_eq!(review["disclosureVersion"], 2);
    assert!(review[version].is_string());
    let revision = serde_json::from_value(review["expectedRevision"].clone()).unwrap();
    let token = serde_json::from_value(review["reviewToken"].clone()).unwrap();
    let snapshot = super::approve_peon_review(&state, revision, token).unwrap();
    let mut route = super::peon_route::PreparedPeonRoute::capture(&state).unwrap();
    assert_eq!(store.capture(&route.binding().unwrap()).unwrap(), None);
    let binding = route.saved_binding(&state, &store).unwrap();
    let grant = route.policy.capture(&store, &binding).unwrap().unwrap();
    let preview = super::preview_peon(&state).unwrap();
    assert_eq!(preview["authorization"], "authorized");
    assert_eq!(preview[policy], "verified");
    let exact = super::peon_route::PreparedPeonRoute::capture(&state)
        .unwrap()
        .binding()
        .unwrap();
    assert!(store
        .verified_status(&exact, || panic!("cache miss"))
        .unwrap());
    assert!(route
        .policy
        .executable()
        .unwrap()
        .starts_with("/private/tmp"));
    assert_eq!(
        route.policy.admit(&store, &binding, grant, true, || 42),
        Ok(Some(42))
    );
    assert_eq!(store.inspect().unwrap(), snapshot);
    let snapshot = store
        .approve(
            snapshot.revision,
            super::tests::binding("other", Purpose::TaskmasterManual),
        )
        .unwrap();
    assert_eq!(
        route.policy.admit(&store, &binding, grant, false, || 43),
        Ok(Some(43))
    );
    state
        .harness_store
        .mutate(&state.harness_catalog, |doc| {
            doc.overrides.entry(provider.into()).or_default().name = Some("Custom name".into());
            Ok(())
        })
        .unwrap();
    assert!(route.revalidate(&state).is_err());
    assert!(route
        .with_selection(&state, || -> Result<(), super::Error> {
            panic!("override admitted")
        })
        .is_err());
    store.revoke_all(snapshot.revision).unwrap();
    assert_eq!(
        route
            .policy
            .admit(&store, &binding, grant, false, || panic!("stale")),
        Ok(None::<()>)
    );
}

#[test]
fn next_prompt_survives_focus_and_is_released_on_accepted_attention() {
    run_proxy_free_child(
        "privacy_authority::peon_dispatch_tests::next_prompt_attention_child",
        &[],
    );
}

#[test]
#[ignore = "child only: loopback Peon response with a real admission receipt"]
fn next_prompt_attention_child() {
    use crate::session_application::{AttentionSignal, SessionApplication};

    assert_eq!(
        std::env::var("ORKWORKS_PEON_DISPATCH_TEST").as_deref(),
        Ok("1")
    );
    let server = LoopbackOllama::start(
        r#"{"confidence":0.9,"promptSuggestion":{"prompt":"Review the test.","reason":"Test passed.","kind":"review","confidence":0.9}}"#.into(),
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let (mut state, store) = setup_adopted_state(dir.path(), &server.origin, "qwen-peon");
    Arc::get_mut(&mut state).unwrap().peon.config.enabled = true;
    let binding = PreparedPeonRoute::capture(&state)
        .unwrap()
        .binding()
        .unwrap();
    store.approve(None, binding).unwrap();
    let id = "next-prompt-attention";
    let (_, _hook_commands) =
        insert_test_session_with_commands(&state, id, "active", &["test passed"]);
    {
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().metadata;
        let mut metadata = store.read_session(id).unwrap();
        metadata.lifecycle = "alive".into();
        metadata.terminal_outcome = None;
        metadata.connectivity = "online".into();
        store.write_session(&metadata);
    }
    let rows = vec!["test passed".to_string()];
    let applied = state.providers.get_applied();
    let output = run_peon_output_for_caller(&state, &rows, applied, None, None, || true);
    let candidate = output.run_result.inference.unwrap().prompt_suggestion;
    let mut info = {
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).unwrap();
        handle.info.lifecycle = "alive".into();
        handle.info.attention = Some("idle".into());
        handle.info.observed_status = Some("done".into());
        handle.info.provenance.attention_source = Some("agent".into());
        handle.info.provenance.attention_origin = Some("harness_hook".into());
        handle.info.provenance.attention_updated_at = Some(crate::workspace_runtime::iso_now());
        let stamp = crate::next_prompt::begin(handle);
        let revision = handle.runtime.peon_output_revision;
        crate::next_prompt::finish(handle, stamp, revision, candidate, output.admission);
        handle.info.clone()
    };
    for frame in ["\x1b[O", "\x1b[I"] {
        let _ = crate::runtime::terminal_runtime::record_terminal_input(&state, id, frame);
    }
    crate::next_prompt::project(&state, std::slice::from_mut(&mut info));
    assert_eq!(info.next_prompt_enabled, Some(true));
    assert!(info.prompt_suggestion.is_some());
    assert_eq!(server.hits(), 1);

    // No subsequent projection or new output should be needed for removal.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let app = SessionApplication::new(state.clone());
    let signal = AttentionSignal {
        status: "waiting_for_input".into(),
        message: Some("Continue?".into()),
        plan_path: crate::metadata::PlanPathUpdate::Unchanged,
        observed_at: None,
        cwd: None,
        source: None,
        event: None,
        hook_fingerprint: None,
        report_token: None,
    };
    rt.block_on(app.report_attention(id, signal)).unwrap();
    let sessions = state.sessions.lock().unwrap();
    let handle = &sessions[id];
    assert_eq!(handle.info.attention.as_deref(), Some("needs_you"));
    assert!(handle.runtime.next_prompt.is_empty());
    drop(sessions);

    // Exercise the actual Codex parser and attention commit before starting
    // inference. The provider supplies text, never the completion evidence.
    use crate::runtime::terminal_status::{Profile, Reader};
    let id = "next-prompt-codex";
    let (generation, mut codex_commands) =
        insert_test_session_with_commands(&state, id, "active", &["test passed"]);
    {
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().metadata;
        let mut metadata = store.read_session(id).unwrap();
        metadata.lifecycle = "alive".into();
        metadata.harness = "codex".into();
        store.write_session(&metadata);
    }
    {
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).unwrap();
        handle.info.lifecycle = "alive".into();
        handle.info.harness = Some("codex".into());
        handle.info.harness_id = Some("codex".into());
        handle.runtime.terminal_status_profile = Some(Profile::Codex);
    }
    let mut reader = Reader::new(Profile::Codex);
    let trace = b"\x1b]7501;state=working:app=codex\x07\x1b]7501;state=done:app=codex\x07";
    for status in reader.feed(trace) {
        assert!(app.apply_terminal_status(id, generation, status));
    }
    let (stamp, revision, cursor) = {
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).unwrap();
        let stamp = crate::next_prompt::begin(handle);
        let cursor = handle.runtime.replay.next_cursor();
        handle.runtime.replay.push(b"\x1b[0m".to_vec());
        (stamp, handle.runtime.peon_output_revision, cursor)
    };
    let applied = state.providers.get_applied();
    let output = run_peon_output_for_caller(&state, &rows, applied, None, None, || true);
    let candidate = output.run_result.inference.unwrap().prompt_suggestion;
    let mut info = {
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).unwrap();
        crate::next_prompt::finish(handle, stamp, revision, candidate, output.admission);
        handle.info.clone()
    };
    crate::next_prompt::project(&state, std::slice::from_mut(&mut info));
    let wire = serde_json::to_value(&info).unwrap();
    assert_eq!(wire["attentionSource"], "backend_inference");
    assert_eq!(wire["attentionOrigin"], "codex_terminal");
    assert_eq!(wire["promptSuggestion"]["codexDone"], true);
    assert_eq!(wire["promptSuggestion"]["outputCursor"], cursor);
    assert_eq!(server.hits(), 2);

    // The native driver closes its command channel before the durable ending
    // transition settles. A previously published suggestion must disappear
    // immediately, even while the live metadata still says alive/active.
    codex_commands.close();
    let mut info = state.sessions.lock().unwrap()[id].info.clone();
    assert_eq!(info.lifecycle, "alive");
    assert_eq!(info.lifecycle_phase, "active");
    crate::next_prompt::project(&state, std::slice::from_mut(&mut info));
    assert!(info.prompt_suggestion.is_none());
    let mut sessions = state.sessions.lock().unwrap();
    let handle = sessions.get_mut(id).unwrap();
    assert!(handle.runtime.next_prompt.is_empty());
    assert!(crate::next_prompt::begin(handle).is_none());
}
