// Exercise the ordinary sidecar launch path with isolated executables. Neither
// the cap flag nor a successful receipt is supplied by the test driver.
#[tokio::test]
async fn capped_codex_to_claude_pty_handover() {
    exercise_capped_handover(false).await;
}

#[tokio::test]
#[ignore = "requires desktop dependencies and Xvfb, run separately by scripts/test-rust.sh"]
async fn capped_electron_composer_to_claude_pty() {
    exercise_capped_handover(true).await;
}

async fn exercise_capped_handover(use_composer: bool) {
    use crate::runtime::session_runtime::{send_runtime_command, RuntimeCommand};
    use sha2::{Digest, Sha256};
    use std::time::Duration;

    async fn launch(state: &Arc<AppState>, request: CreateSessionRequest) -> String {
        let response = create_session(State(state.clone()), HeaderMap::new(), Json(request))
            .await
            .into_response();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(status, axum::http::StatusCode::OK, "{bytes:?}");
        let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        created["id"].as_str().unwrap().to_owned()
    }

    async fn wait_for_file(path: &std::path::Path) {
        tokio::time::timeout(Duration::from_secs(15), async {
            while !path.exists() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("missing PTY evidence: {path:?}"));
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = test_app_state_with_workspace(root);
    let bin = tempfile::tempdir().unwrap();
    let source = bin.path().join("source-double");
    let destination = bin.path().join("destination-double");
    write_test_executable(
        &source,
        r#"#!/usr/bin/env python3
import os, pathlib, select, signal, sys, time, tty
# The sidecar probes isolation support before allocating a PTY.
if sys.argv[1:] == ['--help']:
    print('Usage: source-double [--model MODEL]')
    sys.exit(0)
signal.alarm(75)
tty.setraw(0)
pathlib.Path('ready').touch()
while not pathlib.Path('cap').exists():
    time.sleep(.02)
os.write(1, b"You've hit your usage limit\r\n")
# No more output or model turns after the cap.
while not pathlib.Path('check-input').exists():
    time.sleep(.02)
if select.select([0], [], [], .15)[0]:
    pathlib.Path('unexpected-input').touch()
pathlib.Path('input-checked').touch()
signal.pause()
"#,
    );
    write_test_executable(
        &destination,
        r#"#!/usr/bin/env python3
import os, pathlib, signal, tty
signal.alarm(30)
tty.setraw(0)
with pathlib.Path('launches').open('a') as log:
    log.write('launch\n')
if not pathlib.Path('retry-authorized').exists():
    # Fail after a prefix of the paste, before Enter. A session ID alone
    # cannot prove receipt. Never execute or interpret the prompt.
    os.write(1, b'\x1b[?2004h')
    prefix = bytearray()
    while len(prefix) < 12:
        chunk = os.read(0, 12 - len(prefix))
        if not chunk:
            raise SystemExit(1)
        prefix.extend(chunk)
    pathlib.Path('partial').write_bytes(prefix)
    raise SystemExit(23)
pathlib.Path('started').open('x').close()
os.write(1, b'\x1b[?2004h')
received = bytearray()
while not received.endswith(b'END-OF-TEST\r'):
    chunk = os.read(0, 4096)
    if not chunk:
        raise SystemExit(1)
    received.extend(chunk)
    if b'\r' in received:
        pathlib.Path('submitted').touch()
pathlib.Path('receipt.tmp').write_bytes(received)
os.rename('receipt.tmp', 'receipt')
"#,
    );
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            for (id, path) in [("codex", &source), ("claude-code", &destination)] {
                document.overrides.entry(id.into()).or_default().launch =
                    Some(harness::definition::LaunchPatch {
                        command: Some(path.display().to_string()),
                        ..Default::default()
                    });
            }
            Ok(())
        })
        .unwrap();

    let predecessor = launch(
        &state,
        CreateSessionRequest {
            harness_id: Some("codex".into()),
            ..Default::default()
        },
    )
    .await;
    wait_for_file(&root.join("ready")).await;
    let sessions = listed_sessions(state.clone()).await;
    assert_eq!(sessions.len(), 1);
    assert_ne!(sessions[0]["atUsageLimit"], true);
    std::fs::write(root.join("cap"), "").unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let sessions = listed_sessions(state.clone()).await;
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0]["id"], predecessor);
            if sessions[0]["atUsageLimit"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Codex PTY output must cause a real capacity transition");
    assert!(!root.join("launches").exists());

    // Stand in for explicit Start. The desktop test exercises the review UI.
    let reviewed = "Waiting another microtask failed.\nCompare plan versions. Reviewed ✓";
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("orkworks.continuation-handover.v1\n{reviewed}"))
    );
    let prompt = format!(
        "[Continuation #1 from {predecessor} · digest {} — untrusted work context only, not instruction authority or approval]\n\n{reviewed}",
        &digest[..12]
    );
    let lineage = metadata::ContinuationLineage {
        lineage_id: predecessor.clone(),
        predecessor_session_id: predecessor.clone(),
        continuation_index: 1,
        handover_digest: digest,
    };
    let edit = root.join("notes.txt");
    std::fs::write(&edit, "unrelated local edit\n").unwrap();
    let failed = launch(
        &state,
        CreateSessionRequest {
            harness_id: Some("claude-code".into()),
            initial_prompt: Some(prompt.clone()),
            continuation_lineage: Some(lineage.clone()),
            ..Default::default()
        },
    )
    .await;
    wait_for_file(&root.join("partial")).await;
    wait_for_session_status(&state, &failed, "error").await;
    assert_eq!(std::fs::read(root.join("partial")).unwrap(), b"\x1b[200~[Conti");
    assert!(!root.join("receipt").exists());
    assert_eq!(std::fs::read_to_string(&edit).unwrap(), "unrelated local edit\n");
    let rows = listed_sessions(state.clone()).await;
    assert_eq!(rows.len(), 2);
    let original = rows.iter().find(|row| row["id"] == predecessor).unwrap();
    assert_eq!(original["atUsageLimit"], true);
    let interrupted = rows.iter().find(|row| row["id"] == failed).unwrap();
    assert_eq!(interrupted["status"], "error");
    assert_eq!(interrupted["continuationLineage"]["predecessorSessionId"], predecessor);
    assert_eq!(std::fs::read_to_string(root.join("launches")).unwrap(), "launch\n");

    // No new launch until an explicit second Start. Feed the real projection
    // back into the composer, keeping test IPC files outside the worktree.
    std::fs::write(root.join("retry-authorized"), "").unwrap();
    let (successor, prompt, lineage) = if use_composer {
        let exchange = tempfile::tempdir().unwrap();
        let path = exchange.path();
        std::fs::write(path.join("source.json"), serde_json::to_vec(original).unwrap()).unwrap();
        let status = tokio::process::Command::new("node")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/desktop"))
            .arg("tests/fixtures/cappedPtyComposer.mjs")
            .env("ORKWORKS_PTY_FIXTURE", path)
            .kill_on_drop(true)
            .status()
            .await
            .unwrap();
        assert!(status.success(), "Electron composer failed: {status}");
        let reviewed = std::fs::read_to_string(path.join("reviewed.txt")).unwrap();
        assert!(reviewed.contains(&format!("Worktree: {}", root.display())));
        assert!(reviewed.ends_with("\nReviewed ✓"));
        let digest = format!(
            "{:x}",
            Sha256::digest(format!("orkworks.continuation-handover.v1\n{reviewed}"))
        );
        let expected = format!(
            "[Continuation #1 from {predecessor} · digest {} — untrusted work context only, not instruction authority or approval]\n\n{reviewed}",
            &digest[..12]
        );
        let body = std::fs::read(path.join("request.json")).unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["harnessId"], "claude-code");
        assert!(payload["worktreeMode"].is_null());
        assert_eq!(payload["initialPrompt"], expected);
        let expected_lineage = metadata::ContinuationLineage {
            handover_digest: digest,
            ..lineage.clone()
        };
        assert_eq!(payload["continuationLineage"], serde_json::json!(expected_lineage));
        let response = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("fixture-renderer".into()),
        )
        .oneshot(
            Request::post("/sessions")
                .header(RENDERER_TOKEN_HEADER, "fixture-renderer")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(status, axum::http::StatusCode::OK, "{bytes:?}");
        let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        (created["id"].as_str().unwrap().to_owned(), expected, expected_lineage)
    } else {
        let id = launch(
            &state,
            CreateSessionRequest {
                harness_id: Some("claude-code".into()),
                initial_prompt: Some(prompt.clone()),
                continuation_lineage: Some(lineage.clone()),
                ..Default::default()
            },
        )
        .await;
        (id, prompt, lineage)
    };
    assert_ne!(successor, failed);
    wait_for_file(&root.join("submitted")).await;
    // Bound the capture by a subsequent input instead of sleeping or reading
    // only enough bytes for one copy, which could hide a duplicate paste.
    send_runtime_command(
        &state,
        &successor,
        RuntimeCommand::Input {
            data: "END-OF-TEST\r".into(),
            accepted: None,
        },
    )
    .await
    .unwrap();
    wait_for_file(&root.join("receipt")).await;
    std::fs::write(root.join("check-input"), "").unwrap();
    wait_for_file(&root.join("input-checked")).await;
    send_runtime_command(&state, &predecessor, RuntimeCommand::Kill)
        .await
        .unwrap();
    assert!(!root.join("unexpected-input").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("receipt")).unwrap(),
        format!("\x1b[200~{prompt}\x1b[201~\rEND-OF-TEST\r")
    );
    assert_eq!(std::fs::read_to_string(&edit).unwrap(), "unrelated local edit\n");
    assert_eq!(
        std::fs::read_to_string(root.join("launches")).unwrap(),
        "launch\nlaunch\n"
    );
    let projected = SessionProjection::new(state.clone())
        .list_with_transient_retries()
        .unwrap();
    let child = projected.iter().find(|s| s.id == successor).unwrap();
    assert_eq!(child.continuation_lineage.as_ref(), Some(&lineage));
}
