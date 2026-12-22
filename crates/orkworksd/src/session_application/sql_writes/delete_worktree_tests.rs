//! Captured Delete against real managed worktrees: removal is clean-only, runs
//! after close, and never decides whether the session itself is deleted.
use super::organization_tests::{finalize, fixture, input_runtime, CREATED, ID};
use super::*;
use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord};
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
            ID,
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
        let done = writes
            .finish_deletion(ID.into(), CREATED.into())
            .await
            .unwrap();
        assert!(!done.detached);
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
