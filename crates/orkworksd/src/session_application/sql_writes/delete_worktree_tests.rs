//! Captured Delete against real managed worktrees: removal is clean-only, runs
//! after close, and never decides whether the session itself is deleted.
use super::organization_tests::{finalize, fixture, input_runtime, CREATED, ID};
use super::*;
use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord};
use crate::session_store::EffectiveOrganizationLookup;
use crate::test_support::isolated_git_fixture as git_fixture;
use std::path::Path;

/// `None` in the parent process: the exact test runs again under a private home.
async fn private_home(test: &str) -> Option<PathBuf> {
    let name = format!("session_application::sql_writes::delete_worktree_tests::{test}");
    let home = git_fixture::home(&name, "orkworks-sql-delete-", "delete_worktree_tests.rs").await?;
    git_fixture::bind_installation_home(&home);
    Some(home)
}

async fn provision(state: &Arc<AppState>, store: &SessionStore) -> ManagedWorktreeRecord {
    provision_for(state, store, ID).await
}

pub(crate) async fn provision_for(
    state: &Arc<AppState>,
    store: &SessionStore,
    id: &str,
) -> ManagedWorktreeRecord {
    let workspace = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .path
        .clone();
    let repo = git2::Repository::init(&workspace).unwrap();
    std::fs::write(workspace.join("README.md"), "fixture\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let author = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
    repo.commit(
        Some("refs/heads/main"),
        &author,
        &author,
        "initial",
        &tree,
        &[],
    )
    .unwrap();
    repo.set_head("refs/heads/main").unwrap();
    let record =
        crate::managed_worktree::provision_managed_worktree(&workspace, "main", Some("delete"))
            .await
            .unwrap()
            .record;
    store
        .apply_organization_mutation(crate::session_store::testing_attach_worktree(
            id,
            CREATED,
            record.clone(),
        ))
        .await
        .unwrap();
    record
}

fn recorded(store: &SessionStore) -> (ManagedWorktreeCleanupStatus, u8) {
    let path = store.location().0.join("session-store/v1.sqlite");
    let db = rusqlite::Connection::open(path).unwrap();
    let (worktree, progress): (String, u8) = db
        .query_row(
            "SELECT o.managed_worktree,j.progress FROM organization o JOIN deletion_jobs j ON j.id=o.id WHERE o.id=?1",
            [ID],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let worktree: ManagedWorktreeRecord = serde_json::from_str(&worktree).unwrap();
    (worktree.cleanup_status, progress)
}

#[tokio::test]
async fn sql_delete_keeps_a_dirty_worktree_and_names_it_after_closing_a_live_session() {
    let Some(_home) =
        private_home("sql_delete_keeps_a_dirty_worktree_and_names_it_after_closing_a_live_session")
            .await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, mut killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    let view = writes.capture_organization(ID.into()).await.unwrap();
    let action = tokio::spawn(view.begin_delete());
    killed.changed().await.unwrap();
    // Written while the session is closing, so only a check after close sees it.
    let unsaved = Path::new(&worktree.root).join("unsaved.txt");
    std::fs::write(&unsaved, "work\n").unwrap();
    finalize(&state, &writes).await;
    drop(commands);

    let admitted = action.await.unwrap().unwrap();
    assert_eq!(admitted.outcome, Outcome::Committed);
    let notice = admitted.preserved_worktree.unwrap();
    assert_eq!(notice.preserved_worktree_path, worktree.root);
    assert!(!notice.reason.trim().is_empty());
    assert_eq!(std::fs::read(&unsaved).unwrap(), b"work\n");
    assert!(store.get(ID.into()).await.unwrap().is_none());
    assert_eq!(
        recorded(&store),
        (ManagedWorktreeCleanupStatus::RetainedDirty, 0x20)
    );

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // The receipt above may never arrive, so completion names the path too.
        super::activated::finish_startup(state.clone(), store.clone(), Vec::new()).await;
        let notices = store.notices();
        let finished = crate::session_store::Cleanup::Finished {
            pending_deletions: 0,
        };
        assert_eq!(notices.cleanup, finished);
        assert_eq!(
            notices.kept_worktrees,
            [crate::session_store::KeptWorktree {
                preserved_worktree_path: notice.preserved_worktree_path,
                reason: notice.reason,
            }]
        );
        assert!(unsaved.exists(), "completion must not touch the worktree");
    }
}

#[tokio::test]
async fn sql_delete_removes_a_clean_worktree_and_reports_nothing_preserved() {
    let Some(_home) =
        private_home("sql_delete_removes_a_clean_worktree_and_reports_nothing_preserved").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    finalize(&state, &writes).await;
    drop(commands);
    let view = writes.capture_organization(ID.into()).await.unwrap();
    let admitted = view.begin_delete().await.unwrap();
    assert!(admitted.preserved_worktree.is_none());
    assert!(!Path::new(&worktree.root).exists());
    assert_eq!(
        recorded(&store),
        (ManagedWorktreeCleanupStatus::Removed, 0x20)
    );
}

#[tokio::test]
async fn sql_delete_leaves_a_worktree_another_live_session_uses() {
    let Some(_home) = private_home("sql_delete_leaves_a_worktree_another_live_session_uses").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    finalize(&state, &writes).await;
    drop(commands);
    let _other = input_runtime(&state, Path::new(&worktree.root));
    let view = writes.capture_organization(ID.into()).await.unwrap();
    let admitted = view.begin_delete().await.unwrap();
    let notice = admitted.preserved_worktree.unwrap();
    assert!(notice.reason.contains("Another active session"));
    assert!(Path::new(&worktree.root).is_dir());
    assert_eq!(
        recorded(&store),
        (ManagedWorktreeCleanupStatus::RemovalFailed, 0x20)
    );
}

#[tokio::test]
async fn sql_delete_never_removes_a_worktree_before_canonical_finalization() {
    let Some(_home) =
        private_home("sql_delete_never_removes_a_worktree_before_canonical_finalization").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    finalize(&state, &writes).await;
    drop(commands);
    let view = writes.capture_organization(ID.into()).await.unwrap();
    // Memory still says closed while the canonical record has regressed.
    let path = store.location().0.join("session-store/v1.sqlite");
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE sessions SET metadata=json_set(metadata,'$.lifecycle','alive') WHERE id=?1",
            [ID],
        )
        .unwrap();
    assert!(matches!(
        view.begin_delete().await,
        Err(StoreError::Conflict)
    ));
    assert!(Path::new(&worktree.root).is_dir());
    assert!(store
        .pending_deletions(None, 1)
        .await
        .unwrap()
        .jobs
        .is_empty());
}

#[tokio::test]
async fn sql_delete_finishes_without_its_caller_once_the_worktree_is_gone() {
    let Some(_home) =
        private_home("sql_delete_finishes_without_its_caller_once_the_worktree_is_gone").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    finalize(&state, &writes).await;
    drop(commands);
    let lane = store.runtime_lane(ID).unwrap().lock_owned().await;
    let (ready, waiting) = oneshot::channel();
    *writes.before_organization_lane.lock().unwrap() = Some(ready);
    let view = writes.capture_organization(ID.into()).await.unwrap();
    let action = tokio::spawn(view.begin_delete());
    waiting.await.unwrap();
    assert!(!Path::new(&worktree.root).exists());
    action.abort();
    let _ = action.await;
    drop(lane);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while store.get(ID.into()).await.unwrap().is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a lost caller stranded a session whose worktree is gone");
    assert_eq!(
        recorded(&store),
        (ManagedWorktreeCleanupStatus::Removed, 0x20)
    );
}

#[tokio::test]
async fn sql_delete_refused_after_removal_records_that_the_worktree_is_gone() {
    let Some(_home) =
        private_home("sql_delete_refused_after_removal_records_that_the_worktree_is_gone").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _killed, commands) = fixture().await;
    let worktree = provision(&state, &store).await;
    finalize(&state, &writes).await;
    drop(commands);
    let lane = store.runtime_lane(ID).unwrap().lock_owned().await;
    let (ready, waiting) = oneshot::channel();
    *writes.before_organization_lane.lock().unwrap() = Some(ready);
    let view = writes.capture_organization(ID.into()).await.unwrap();
    let action = tokio::spawn(view.begin_delete());
    waiting.await.unwrap();
    store
        .mutate_internal(
            ID.into(),
            CREATED.into(),
            None,
            crate::metadata::internal_mutations::InternalMutation::UserTitle {
                title: Some("Later title".into()),
            },
        )
        .await
        .unwrap();
    drop(lane);
    assert!(matches!(action.await.unwrap(), Err(StoreError::Conflict)));
    assert!(!Path::new(&worktree.root).exists());
    assert!(store.get(ID.into()).await.unwrap().is_some());
    let EffectiveOrganizationLookup::Known(view) = store
        .effective_organization(ID.into(), CREATED.into(), false)
        .await
        .unwrap()
    else {
        panic!("session lost");
    };
    assert_eq!(
        view.managed_worktree_custody.unwrap().cleanup_status,
        ManagedWorktreeCleanupStatus::Removed
    );
    // Nothing is left to settle, so the retry deletes the session.
    let view = writes.capture_organization(ID.into()).await.unwrap();
    assert!(view
        .begin_delete()
        .await
        .unwrap()
        .preserved_worktree
        .is_none());
}
