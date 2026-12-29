use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::PROGRAM_BYTES;
use std::{fs, path::PathBuf};

const OTHER: &[u8] = b"unverified fixture v2";

fn assert_no_child(state: &AppState, id: uuid::Uuid) {
    assert!(state.sessions.lock().unwrap().is_empty());
    let workspace = state.workspace.lock().unwrap();
    let metadata = &workspace.as_ref().unwrap().metadata;
    assert!(metadata.read_session(&id.to_string()).is_none());
}

#[tokio::test]
async fn correct_path_and_stable_file_with_wrong_bytes_cannot_enter_admission() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let id = uuid::Uuid::new_v4();
    // The owner will hold this file from the start. Neither the name nor
    // the stamp changes once the reservation exists.
    assert_eq!(PROGRAM_BYTES.len(), OTHER.len());
    fs::write(test_program(dir.path()), OTHER).unwrap();
    let reserved = reserve(&state, id, None);
    let result = admit(&state, &reserved).await;
    assert!(matches!(result, Err(SessionError::Conflict)));
    assert_no_child(&state, id);

    // The same Codex request without a research reservation still goes
    // through ordinary admission. Do not start the prepared command.
    let ordinary = admit_new_session(state.clone(), approved_request(), git::detect)
        .await
        .unwrap();
    assert_eq!(ordinary.startup.command.program, test_program(dir.path()));
    assert_ne!(ordinary.info.id, id.to_string());
}

#[tokio::test]
async fn executable_change_during_git_scan_prevents_session_writes() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let id = uuid::Uuid::new_v4();
    let reserved = reserve(&state, id, None);
    let program = test_program(dir.path());
    let result = admit_research(
        state.clone(),
        approved_request(),
        move |path| {
            fs::write(&program, OTHER).unwrap();
            git::detect(path)
        },
        reserved.issue(),
    )
    .await;
    assert_eq!(fs::read(test_program(dir.path())).unwrap(), OTHER);
    assert!(matches!(result, Err(SessionError::Conflict)));
    assert_no_child(&state, id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn executable_drift_preserves_the_existing_sql_workspace() {
    let fixture = adopted_sql().await;
    let host = fixture.store.get(fixture.id.into()).await.unwrap().unwrap();
    let id = uuid::Uuid::new_v4();
    let reserved = reserve(&fixture.state, id, None);
    fs::write(test_program(fixture._dir.path()), OTHER).unwrap();
    let result = admit(&fixture.state, &reserved).await;
    assert!(matches!(result, Err(SessionError::Conflict)));
    assert!(fixture.store.get(id.to_string()).await.unwrap().is_none());
    assert_eq!(
        fixture.store.get(fixture.id.into()).await.unwrap(),
        Some(host)
    );
    let sessions = fixture.state.sessions.lock().unwrap();
    assert!(sessions.contains_key(fixture.id));
    assert!(!sessions.contains_key(&id.to_string()));
}

#[tokio::test]
async fn replacement_while_registration_is_blocked_cannot_create_a_child() {
    use std::time::{Duration, Instant};
    let mut outcomes = Vec::new();
    for sql in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let fixture = if sql { Some(adopted_sql().await) } else { None };
        let (state, root) = match &fixture {
            Some(f) => (f.state.clone(), f._dir.path()),
            None => (adopted(dir.path()), dir.path()),
        };
        let id = uuid::Uuid::new_v4();
        let reserved = reserve(&state, id, None);
        let program = PathBuf::from(test_program(root));
        let owner = state.clone();
        let (held, ready) = tokio::sync::oneshot::channel();
        let (scanned, start) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _sessions = owner.sessions.lock().unwrap();
            held.send(()).unwrap();
            let timeout = Duration::from_secs(15);
            start.recv_timeout(timeout).unwrap();
            // After the scan, registration holds the workspace while it
            // waits for our session lock. Never wait for the workspace here.
            let deadline = Instant::now() + timeout;
            while owner.workspace.try_lock().is_ok() {
                assert!(Instant::now() < deadline, "registration did not start");
                std::thread::yield_now();
            }
            fs::rename(&program, program.with_extension("saved")).unwrap();
            fs::write(&program, OTHER).unwrap();
        });
        ready.await.unwrap();
        let result = admit_research(
            state.clone(),
            approved_request(),
            move |path| {
                let context = git::detect(path);
                scanned.send(()).unwrap();
                context
            },
            reserved.issue(),
        )
        .await;
        worker.join().unwrap();
        let child = id.to_string();
        let saved = if let Some(f) = fixture {
            f.store.get(child.clone()).await.unwrap().is_some()
        } else {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.read_session(&child).is_some()
        };
        let registered = state.sessions.lock().unwrap().contains_key(&child);
        outcomes.push((
            matches!(result, Err(SessionError::Conflict)),
            registered,
            saved,
        ));
    }
    assert_eq!(
        outcomes,
        [(true, false, false); 2],
        "(refused, live, saved) for JSON and SQL"
    );
}

#[tokio::test]
async fn replacing_the_executable_with_equal_bytes_spends_the_admission() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let program = PathBuf::from(&admitted.startup.command.program);
    let saved = program.with_extension("saved");
    fs::rename(&program, &saved).unwrap();
    fs::write(&program, PROGRAM_BYTES).unwrap();
    assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
    assert!(admitted.original.is_none());
    fs::remove_file(&program).unwrap();
    fs::rename(saved, program).unwrap();
    let id = admitted.info.id.parse().unwrap();
    let repaired = reserve(&state, id, None).attach(&admitted.info.created_at);
    assert!(admitted.bind_with_peer(Some(repaired)).await.is_none());
}

#[tokio::test]
async fn a_missing_executable_retires_a_bound_generation_permanently() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
    assert!(launch.current(&state).await.is_some());
    let program = PathBuf::from(&admitted.startup.command.program);
    let saved = program.with_extension("saved");
    fs::rename(&program, &saved).unwrap();
    assert!(launch.current(&state).await.is_none());
    fs::rename(saved, program).unwrap();
    assert!(launch.current(&state).await.is_none());
}

#[tokio::test]
async fn a_replaced_program_directory_cannot_redirect_an_admitted_child() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let path = PathBuf::from(&admitted.startup.command.program);
    let tools = path.parent().unwrap();
    let moved = tools.with_extension("saved");
    // Windows refuses to rename a directory containing an open file.
    // Park the file outside it without closing the owner's handle.
    let parked = dir.path().join(path.file_name().unwrap());
    fs::rename(&path, &parked).unwrap();
    fs::rename(tools, &moved).unwrap();
    fs::rename(parked, moved.join(path.file_name().unwrap())).unwrap();
    fs::create_dir(tools).unwrap();
    fs::write(path, PROGRAM_BYTES).unwrap();
    // The held directory still contains the correct name, file and bytes.
    assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
    assert!(admitted.original.is_none());
}

#[tokio::test]
async fn an_aliased_program_cannot_back_a_generation() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
    let path = PathBuf::from(&admitted.startup.command.program);
    fs::hard_link(&path, path.with_extension("alias")).unwrap();
    assert!(launch.current(&state).await.is_none());
}

#[test]
fn cancelling_a_pending_file_check_retires_the_generation() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap()
        .block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let state = adopted(dir.path());
            let (mut admitted, proof) = prepared(&state).await;
            let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();

            // Occupy the only blocking thread. Poll the next check exactly
            // once and drop it before a result can arrive.
            let (release, wait) = std::sync::mpsc::channel();
            let (started, ready) = tokio::sync::oneshot::channel();
            let worker = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                let _ = wait.recv();
            });
            ready.await.unwrap();
            tokio::select! {
                biased;
                _ = launch.current(&state) => panic!("check finished while the worker was busy"),
                _ = std::future::ready(()) => {}
            }
            release.send(()).unwrap();
            worker.await.unwrap();
            assert!(launch.current(&state).await.is_none());
        });
}
