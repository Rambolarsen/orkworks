use super::{
    peon_dispatch::{
        run_peon_output_for_caller, run_peon_title_for_caller, PeonPrivacyBlockReason,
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
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

fn read_http_request(stream: &mut std::net::TcpStream) {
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
}

struct LoopbackOllama {
    origin: String,
    hits: Arc<AtomicUsize>,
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
        let hits_clone = hits.clone();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        hits_clone.fetch_add(1, Ordering::AcqRel);
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        read_http_request(&mut stream);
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
    let workspace_path = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .path
        .display()
        .to_string();
    let mut runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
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
    generation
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

fn run_proxy_free_child(test_name: &str, extra_env: &[(&str, &str)]) {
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
