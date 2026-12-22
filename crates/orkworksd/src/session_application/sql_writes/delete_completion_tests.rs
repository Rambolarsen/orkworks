//! Final completion, and resuming jobs that an earlier process left behind.
use super::delete_replay_tests::deleted;
use super::organization_tests::{root, CREATED, ID};
use super::*;
use crate::session_store::DELETE_PROGRESS_ALL_REQUIRED;

async fn progress(store: &SessionStore, id: &str) -> Option<u8> {
    store
        .deletion_record(id.into(), CREATED.into())
        .await
        .unwrap()
        .map(|record| record.job.progress)
}
async fn record_all(store: &SessionStore) {
    store
        .deletion_progress(ID.into(), CREATED.into(), DELETE_PROGRESS_ALL_REQUIRED)
        .await
        .unwrap();
}
fn pending_journal(state: &Arc<AppState>) -> PathBuf {
    let journal = root(state).join("recommendations/.rollup-transactions/sql-delete-v1-left");
    std::fs::create_dir_all(&journal).unwrap();
    journal
}

#[tokio::test]
async fn sql_finish_removes_payloads_then_the_job_and_forgets_the_closed_runtime() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    let legacy = root(&state).join(format!("sessions/{ID}.json"));
    let legacy_bytes = std::fs::read(&legacy).unwrap();
    let generation = history_generation(&store);
    assert!(state.sessions.lock().unwrap().contains_key(ID));

    let done = writes
        .finish_deletion(ID.into(), CREATED.into())
        .await
        .unwrap();
    assert!(!done.detached);
    assert_eq!(progress(&store, ID).await, None);
    for suffix in ["ndjson", "terminal", "terminal-size"] {
        assert!(!root(&state).join(format!("events/{ID}.{suffix}")).exists());
    }
    assert!(!state.sessions.lock().unwrap().contains_key(ID));
    // Pre-cutover JSON is retained backup evidence, not session content.
    assert_eq!(std::fs::read(&legacy).unwrap(), legacy_bytes);
    assert_eq!(
        history_generation(&store),
        generation,
        "removing a hidden row must not invalidate history cursors"
    );
    assert!(matches!(
        writes.finish_deletion(ID.into(), CREATED.into()).await,
        Err(StoreError::Missing)
    ));
}
fn history_generation(store: &SessionStore) -> i64 {
    rusqlite::Connection::open(store.location().0.join("session-store/v1.sqlite"))
        .unwrap()
        .query_row("SELECT generation FROM store_header", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn sql_completion_refuses_each_missing_stage() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    let path = store.location().0.join("session-store/v1.sqlite");
    for missing in [0x01_u8, 0x02, 0x04, 0x08, 0x10, 0x20] {
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE deletion_jobs SET progress=?1",
                [DELETE_PROGRESS_ALL_REQUIRED & !missing],
            )
            .unwrap();
        let view = writes
            .capture_deletion(ID.into(), CREATED.into())
            .await
            .unwrap();
        let identity = store
            .deletion_record(ID.into(), CREATED.into())
            .await
            .unwrap()
            .unwrap()
            .identity;
        assert!(matches!(view.complete().await, Err(StoreError::Conflict)));
        // SQL is the final check even if a caller skips the owner above.
        assert!(matches!(
            store.complete_delete(identity).await,
            Err(StoreError::Conflict)
        ));
    }
    assert!(state.sessions.lock().unwrap().contains_key(ID));
    assert!(progress(&store, ID).await.is_some());
}

#[tokio::test]
async fn sql_completion_waits_for_every_recommendation_journal() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    record_all(&store).await;
    let journal = pending_journal(&state);
    let view = writes
        .capture_deletion(ID.into(), CREATED.into())
        .await
        .unwrap();
    assert!(matches!(view.complete().await, Err(StoreError::Io(_))));
    assert!(journal.is_dir());
    assert_eq!(
        progress(&store, ID).await,
        Some(DELETE_PROGRESS_ALL_REQUIRED)
    );
    std::fs::remove_dir(&journal).unwrap();
    let _ = writes
        .finish_deletion(ID.into(), CREATED.into())
        .await
        .unwrap();
    assert_eq!(progress(&store, ID).await, None);
}

#[tokio::test]
async fn sql_completion_rechecks_the_original_owner_and_reservation() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    record_all(&store).await;
    let capture = || writes.capture_deletion(ID.into(), CREATED.into());

    let view = capture().await.unwrap();
    let organization = super::organization_tests::organization(&state);
    let held = organization.reserve(ID).unwrap();
    assert!(matches!(view.complete().await, Err(StoreError::Conflict)));
    drop(held);

    let view = capture().await.unwrap();
    state
        .session_pids
        .lock()
        .unwrap()
        .insert(ID.into(), std::process::id());
    assert!(matches!(view.complete().await, Err(StoreError::Conflict)));
    state.session_pids.lock().unwrap().remove(ID);
    assert!(state.sessions.lock().unwrap().contains_key(ID));
    assert_eq!(
        progress(&store, ID).await,
        Some(DELETE_PROGRESS_ALL_REQUIRED)
    );
}

#[tokio::test]
async fn sql_completion_survives_caller_loss_after_admission() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    record_all(&store).await;
    let view = writes
        .capture_deletion(ID.into(), CREATED.into())
        .await
        .unwrap();
    let (entered_tx, entered) = oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *writes.replay_admitted.lock().unwrap() = Some((entered_tx, release_rx));
    let action = tokio::spawn(view.complete());
    entered.await.unwrap();
    action.abort();
    let _ = action.await;
    let organization = super::organization_tests::organization(&state);
    assert!(organization.reserve(ID).is_none());
    release.send(()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while organization.reserve(ID).is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(progress(&store, ID).await, None);
    assert!(!state.sessions.lock().unwrap().contains_key(ID));
}

#[tokio::test]
async fn sql_resume_finishes_partial_jobs_after_reopen_and_skips_past_a_stuck_one() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes) = deleted().await;
    let _ = writes
        .capture_deletion(ID.into(), CREATED.into())
        .await
        .unwrap()
        .remove_replay()
        .await
        .unwrap();
    // Sorts first and cannot finish: nobody recorded its worktree settlement.
    for id in ["a-stuck", "z-behind"] {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            id,
            "/workspace",
            "ended",
            CREATED,
            CREATED,
        );
        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        store
            .create(serde_json::to_value(meta).unwrap())
            .await
            .unwrap();
        store
            .begin_delete(id.into(), CREATED.into(), "1".into(), "0".into())
            .await
            .unwrap();
    }
    let (path, workspace) = store.location();
    let (path, workspace) = (path.to_owned(), workspace.to_owned());
    rusqlite::Connection::open(path.join("session-store/v1.sqlite"))
        .unwrap()
        .execute("UPDATE deletion_jobs SET progress=0 WHERE id='a-stuck'", [])
        .unwrap();
    store.close().await.unwrap();

    // A restarted process has no remembered runtime for the deleted session.
    state.sessions.lock().unwrap().remove(ID);
    let reopened = Arc::new(SessionStore::open(path, workspace).await.unwrap());
    let writes = SessionWrites::bind(state, reopened.clone()).unwrap();
    let pass = writes.resume_pending_deletions().await;
    assert_eq!((pass.completed, pass.pending), (2, 1));
    let left = reopened.pending_deletions(None, 10).await.unwrap().jobs;
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id.as_str(), left[0].progress), ("a-stuck", 0x1f));
    assert!(pass.stopped.is_none());
    // An unreadable queue is reported beside the counts, never in their place.
    reopened.close().await.unwrap();
    assert!(writes.resume_pending_deletions().await.stopped.is_some());
}
