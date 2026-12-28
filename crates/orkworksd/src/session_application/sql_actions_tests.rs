//! The same action steps against both stores, then what only SQLite can do.
use super::super::sql_fixture::{live_handle, Fixture, CREATED};
use super::super::sql_writes::delete_worktree_tests::provision_for;
use super::*;
use crate::runtime::peon_runtime::diagnostic_test_guard;
use crate::runtime::session_runtime::RuntimeCommand;
use crate::runtime::terminal_runtime::set_session_status_for_generation;
use crate::session_projection::SessionProjection;
use crate::test_support::{
    isolated_git_fixture as git_fixture, test_app_state_with_workspace, test_session_info,
    test_session_metadata,
};
use crate::AppState;
use std::path::{Path, PathBuf};

pub(crate) const ID: &str = "sql-actions";
type Commands = tokio::sync::mpsc::Receiver<RuntimeCommand>;

/// One session in a workspace of either format.
pub(crate) struct World {
    pub(crate) sql: Option<Fixture>,
    _dir: Option<tempfile::TempDir>,
    pub(crate) state: Arc<AppState>,
    commands: Option<Commands>,
}

impl World {
    pub(crate) async fn live(in_sql: bool) -> Self {
        if in_sql {
            let mut fixture = Fixture::new(ID, "generic", None).await;
            let nothing = tokio::sync::mpsc::channel(1).1;
            let commands = std::mem::replace(&mut fixture.commands, nothing);
            return Self {
                state: fixture.state.clone(),
                sql: Some(fixture),
                _dir: None,
                commands: Some(commands),
            };
        }
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let path = dir.path().display().to_string();
        let mut record =
            test_session_metadata(ID, "One", path.clone(), "running", CREATED, CREATED);
        record.lifecycle = "alive".into();
        record.lifecycle_phase = "active".into();
        let mut info = test_session_info(ID, "One", path, "running", CREATED);
        info.lifecycle = "alive".into();
        info.lifecycle_phase = "active".into();
        let (handle, commands) = live_handle(info);
        state.sessions.lock().unwrap().insert(ID.into(), handle);
        let world = Self {
            sql: None,
            _dir: Some(dir),
            state,
            commands: Some(commands),
        };
        world.json(|metadata| metadata.write_session(&record));
        world
    }

    pub(crate) async fn ended(in_sql: bool) -> Self {
        let mut world = Self::live(in_sql).await;
        world.end().await;
        world
    }

    pub(crate) fn json<R>(&self, read: impl FnOnce(&crate::metadata::MetadataStore) -> R) -> R {
        let workspace = self.state.workspace.lock().unwrap();
        read(&workspace.as_ref().unwrap().metadata)
    }

    pub(crate) fn app(&self) -> SessionApplication {
        SessionApplication::new(self.state.clone())
    }

    /// What the runtime driver does when the process has gone.
    pub(crate) async fn end(&mut self) {
        let generation = self.state.sessions.lock().unwrap()[ID]
            .runtime
            .run_generation();
        set_session_status_for_generation(&self.state, ID, generation, "killed").await;
        if let Some(writes) = self.app().sql_writes() {
            let app = self.app();
            app.settle_ending_sql(writes, ID, generation, "killed")
                .await;
        } else {
            let snapshot = crate::metadata::ObservedStatusSnapshotMetadata {
                value: None,
                source: "process".into(),
                confidence: None,
                observed_at: None,
                attention_origin: None,
            };
            let app = self.app();
            assert!(app.complete_session_ending(ID, generation, snapshot, "killed"));
        }
        self.commands = None;
    }

    pub(crate) async fn shown(&self) -> Option<OrganizationProjection> {
        if let Some(writes) = self.app().sql_writes() {
            let captured = writes.capture_organization(ID.into()).await;
            return captured.ok().map(|captured| captured.projection());
        }
        let list = SessionProjection::new(self.state.clone()).list().unwrap();
        list.into_iter().next().map(|info| info.organization)
    }

    async fn token(&self) -> String {
        self.shown().await.unwrap().session_action_token.unwrap()
    }

    pub(crate) async fn act(
        &self,
        action: SessionAction,
    ) -> Result<SessionActionOutcome, SessionError> {
        let token = self.token().await;
        self.act_as(action, token).await
    }

    async fn act_as(
        &self,
        action: SessionAction,
        token: String,
    ) -> Result<SessionActionOutcome, SessionError> {
        let request = SessionActionRequest { action, token };
        self.app().session_action(ID, request).await
    }

    /// The saved record says the session runs, or that it ended.
    pub(crate) async fn set_record_running(&self, is_running: bool) {
        let (status, phase, lifecycle) = match is_running {
            true => ("running", "active", "alive"),
            false => ("ended", "ended", "dead"),
        };
        if let Some(fixture) = &self.sql {
            database(fixture)
                .execute(
                    "UPDATE sessions SET metadata=json_set(metadata,'$.status',?1,'$.lifecyclePhase',?2,'$.lifecycle',?3)",
                    [status, phase, lifecycle],
                )
                .unwrap();
            return;
        }
        self.json(|metadata| {
            let mut record = metadata.read_session(ID).unwrap();
            record.status = status.into();
            record.lifecycle_phase = phase.into();
            record.lifecycle = lifecycle.into();
            metadata.write_session(&record);
        });
    }

    pub(crate) fn is_known(&self) -> bool {
        self.state.sessions.lock().unwrap().contains_key(ID)
    }
}

pub(crate) fn database(fixture: &Fixture) -> rusqlite::Connection {
    let path = fixture.store.location().0.join("session-store/v1.sqlite");
    rusqlite::Connection::open(path).unwrap()
}

fn told(result: Result<SessionActionOutcome, SessionError>) -> String {
    match result {
        Ok(SessionActionOutcome::Empty) => "done".into(),
        Ok(SessionActionOutcome::Projection(shown)) => format!("done: {}", summary(&shown)),
        Ok(SessionActionOutcome::PreservedWorktree(kept)) => format!("kept: {}", kept.reason),
        Err(error) => format!("{error:?}"),
    }
}

fn summary(shown: &OrganizationProjection) -> String {
    format!(
        "{:?} favorited={} archived_at={} error={:?}",
        shown.session_state,
        shown.favorited,
        shown.archived_at.is_some(),
        shown.session_state_error
    )
}

/// Every step's answer and what the session then looks like.
async fn steps(world: &World, actions: &[SessionAction]) -> Vec<String> {
    let mut seen = Vec::new();
    for action in actions {
        let answer = told(world.act(*action).await);
        let shown = world.shown().await;
        let shown = shown.as_ref().map(summary);
        seen.push(format!("{action:?}: {answer} -> {shown:?}"));
    }
    seen
}

#[tokio::test]
async fn an_ended_session_answers_every_action_as_in_json() {
    use SessionAction::*;
    let _serial = diagnostic_test_guard();
    let actions = [
        Restore, Close, Unfavorite, Archive, Archive, Close, Favorite, Favorite, Unfavorite,
        Restore, Restore, Favorite, Archive, Delete,
    ];
    let mut answers = Vec::new();
    for in_sql in [false, true] {
        let world = World::ended(in_sql).await;
        let stale = world.token().await;
        let mut seen = steps(&world, &actions).await;
        assert!(!world.is_known(), "a deleted session stayed in memory");
        seen.push(told(world.act_as(Delete, stale).await));
        answers.push(seen);
    }
    assert_eq!(answers[0], answers[1]);
    let done = answers[0].iter().filter(|step| step.contains(": done"));
    assert_eq!(done.count(), 7, "{:#?}", answers[0]);
}

#[tokio::test]
async fn a_token_is_good_for_one_change_in_both_stores() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let world = World::ended(in_sql).await;
        let stale = world.token().await;
        world.act(SessionAction::Archive).await.unwrap();
        for action in [
            SessionAction::Delete,
            SessionAction::Restore,
            SessionAction::Favorite,
        ] {
            assert!(matches!(
                world.act_as(action, stale.clone()).await,
                Err(SessionError::ConflictWithMessage(CHANGED))
            ));
        }
        let shown = world.shown().await.unwrap();
        assert_eq!(shown.session_state, Some(SessionState::Archived));
        assert!(!shown.favorited);
    }
}

#[tokio::test]
async fn a_live_session_is_closed_first_in_both_stores() {
    let _serial = diagnostic_test_guard();
    for (in_sql, action, afterwards) in [
        (false, SessionAction::Close, Some(SessionState::Closed)),
        (true, SessionAction::Close, Some(SessionState::Closed)),
        (false, SessionAction::Archive, Some(SessionState::Archived)),
        (true, SessionAction::Archive, Some(SessionState::Archived)),
        (false, SessionAction::Delete, None),
        (true, SessionAction::Delete, None),
    ] {
        let mut world = World::live(in_sql).await;
        let mut killed = world.state.sessions.lock().unwrap()[ID].kill_tx.subscribe();
        let token = world.token().await;
        let app = world.app();
        let asked = tokio::spawn(async move {
            let request = SessionActionRequest { action, token };
            app.session_action(ID, request).await
        });
        killed.changed().await.unwrap();
        // Another action is refused while this one waits for the ending.
        let second = told(world.act(SessionAction::Favorite).await);
        assert!(second.contains(BUSY), "{second}");
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!asked.is_finished(), "{action:?} did not wait for the end");
        world.end().await;
        assert_eq!(told(asked.await.unwrap()), "done");
        let shown = world.shown().await.and_then(|shown| shown.session_state);
        assert_eq!(shown, afterwards, "in_sql={in_sql}");
    }
}

#[tokio::test]
async fn a_close_that_takes_too_long_says_so_and_changes_nothing() {
    let _serial = diagnostic_test_guard();
    let wait = Duration::from_millis(60);
    for action in [
        SessionAction::Close,
        SessionAction::Archive,
        SessionAction::Delete,
    ] {
        let mut world = World::live(true).await;
        let writes = world.app().sql_writes().unwrap();
        let token = world.token().await;
        let request = SessionActionRequest { action, token };
        let late = SessionApplication::session_action_sql(writes, ID, request, wait).await;
        assert!(told(late).contains("Close is still finishing"));
        world.end().await;
        let shown = world.shown().await.unwrap();
        assert_eq!(shown.session_state, Some(SessionState::Closed));
        assert!(!world.json(|metadata| metadata.organization.pending(ID)));
    }
}

#[tokio::test]
async fn an_archived_session_recorded_as_running_is_kept_in_both_stores() {
    let _serial = diagnostic_test_guard();
    let mut answers = Vec::new();
    for in_sql in [false, true] {
        let world = World::ended(in_sql).await;
        world.act(SessionAction::Archive).await.unwrap();
        world.set_record_running(true).await;
        let refused = [SessionAction::Restore, SessionAction::Delete];
        let mut seen = steps(&world, &refused).await;
        seen.push(told(world.app().forget_session(ID).await));
        let shown = world.shown().await.unwrap();
        assert_eq!(shown.session_state, Some(SessionState::Archived));
        world.set_record_running(false).await;
        seen.push(told(world.app().forget_session(ID).await));
        assert!(world.shown().await.is_none());
        seen.push(told(world.app().forget_session(ID).await));
        answers.push(seen);
    }
    assert_eq!(answers[0], answers[1]);
}

#[tokio::test]
async fn forget_refuses_a_live_session_in_both_stores() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let world = World::live(in_sql).await;
        let refused = world.app().forget_session(ID).await;
        assert!(matches!(
            refused,
            Err(SessionError::ConflictWithMessage(UNFINISHED))
        ));
        assert!(world.is_known());
    }
}

#[tokio::test]
async fn a_favorite_clears_the_archive_warning_without_closing() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let world = World::live(in_sql).await;
        let now = chrono::Utc::now();
        let killed = {
            let mut sessions = world.state.sessions.lock().unwrap();
            let handle = sessions.get_mut(ID).unwrap();
            let until = now + chrono::Duration::hours(24);
            handle.runtime.set_auto_archive_warning(now, until);
            handle.kill_tx.subscribe()
        };
        let warned = || {
            let list = SessionProjection::new(world.state.clone());
            tokio::task::spawn_blocking(move || {
                list.list().unwrap()[0].auto_archive_warning.is_some()
            })
        };
        assert!(warned().await.unwrap());
        let steps = steps(
            &world,
            &[SessionAction::Favorite, SessionAction::Unfavorite],
        )
        .await;
        assert!(steps[0].contains("done: Some(Active) favorited=true"));
        assert!(steps[1].contains("done: Some(Active) favorited=false"));
        assert!(!warned().await.unwrap());
        assert!(!*killed.borrow());
    }
}

#[tokio::test]
async fn unfavoriting_an_archived_session_restarts_its_time_in_the_archive() {
    let _serial = diagnostic_test_guard();
    let world = World::ended(true).await;
    world.act(SessionAction::Archive).await.unwrap();
    world.act(SessionAction::Favorite).await.unwrap();
    database(world.sql.as_ref().unwrap())
        .execute("UPDATE organization SET archived_at=?1", [CREATED])
        .unwrap();
    let before = world.shown().await.unwrap().archived_at;
    assert_eq!(before.as_deref(), Some(CREATED));
    world.act(SessionAction::Unfavorite).await.unwrap();
    assert_ne!(world.shown().await.unwrap().archived_at, before);
}

#[tokio::test]
async fn the_kill_route_ends_a_live_session() {
    let _serial = diagnostic_test_guard();
    let world = World::live(true).await;
    let killed = world.state.sessions.lock().unwrap()[ID].kill_tx.subscribe();
    world.app().delete_session(ID).await.unwrap();
    assert!(*killed.borrow());
    let fixture = world.sql.as_ref().unwrap();
    let saved = async {
        while fixture.record().await.lifecycle_phase != "ending" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let saved = tokio::time::timeout(Duration::from_secs(5), saved).await;
    saved.expect("the kill was not saved");
    assert!(!world.json(|metadata| metadata.organization.pending(ID)));
}

#[tokio::test]
async fn delete_removes_the_record_and_its_files() {
    let _serial = diagnostic_test_guard();
    let world = World::ended(true).await;
    let fixture = world.sql.as_ref().unwrap();
    assert!(!fixture.events().is_empty());
    world.act(SessionAction::Delete).await.unwrap();
    assert!(fixture.store.get(ID.into()).await.unwrap().is_none());
    assert!(fixture.events().is_empty());
    let left = fixture.store.pending_deletions(None, 10).await.unwrap();
    assert!(left.jobs.is_empty());
}

#[tokio::test]
async fn a_delete_that_leaves_files_says_so_and_finishes_with_the_next_one() {
    let _serial = diagnostic_test_guard();
    let world = World::ended(true).await;
    let fixture = world.sql.as_ref().unwrap();
    let damaged = world.json(|metadata| metadata.root_path().join("recommendations/private.json"));
    std::fs::create_dir_all(damaged.parent().unwrap()).unwrap();
    std::fs::write(&damaged, "{").unwrap();
    let result = world.act(SessionAction::Delete).await;
    assert!(matches!(result, Err(SessionError::DeletionPending(None))));
    assert!(fixture.store.get(ID.into()).await.unwrap().is_none());
    let list = SessionProjection::new(world.state.clone());
    let list = tokio::task::spawn_blocking(move || list.list()).await;
    assert!(list.unwrap().unwrap().is_empty(), "the session came back");
    // Whatever is asked of it now, it is gone.
    let again = world.app().forget_session(ID).await;
    assert!(matches!(again, Err(SessionError::NotFound)));

    std::fs::remove_file(&damaged).unwrap();
    let writes = world.app().sql_writes().unwrap();
    assert!(writes.settle_deletion(ID, CREATED).await);
    assert!(!world.is_known());
}

#[tokio::test]
async fn a_store_that_does_not_answer_is_named_and_stops_nothing() {
    let _serial = diagnostic_test_guard();
    let world = World::live(true).await;
    let killed = world.state.sessions.lock().unwrap()[ID].kill_tx.subscribe();
    let token = world.token().await;
    let db = database(world.sql.as_ref().unwrap());
    db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    for action in [
        SessionAction::Close,
        SessionAction::Delete,
        SessionAction::Favorite,
    ] {
        let refused = told(world.act_as(action, token.clone()).await);
        assert!(refused.contains("Session storage is not responding"));
    }
    assert!(!*killed.borrow());
    db.execute_batch("ROLLBACK").unwrap();
    db.execute("INSERT INTO organization(id,created_at,choice,revision,changed_at,favorited) VALUES(?1,?2,'closed','not a number',?2,0)", [ID, CREATED])
        .unwrap();
    let refused = told(world.act_as(SessionAction::Delete, token).await);
    assert!(refused.contains("Session state unavailable"), "{refused}");
    assert!(!*killed.borrow());
}

async fn private_home(test: &str) -> Option<PathBuf> {
    let name = format!("session_application::sql_actions::tests::{test}");
    home_for(&name, "sql_actions_tests.rs").await
}

/// `None` in the parent process: the exact test runs again under a private home.
pub(crate) async fn home_for(test: &str, file: &str) -> Option<PathBuf> {
    let home = git_fixture::home(test, "orkworks-sql-actions-", file).await?;
    git_fixture::bind_installation_home(&home);
    Some(home)
}

pub(crate) async fn ended_with_worktree(is_dirty: bool) -> (World, PathBuf) {
    let world = World::ended(true).await;
    let store = world.sql.as_ref().unwrap().store.clone();
    let root = PathBuf::from(provision_for(&world.state, &store, ID).await.root);
    if is_dirty {
        std::fs::write(root.join("unsaved.txt"), "work\n").unwrap();
    }
    (world, root)
}

fn cleanup(shown: &OrganizationProjection) -> ManagedWorktreeCleanupStatus {
    shown.managed_worktree.as_ref().unwrap().cleanup_status
}

#[tokio::test]
async fn archive_removes_a_clean_worktree_and_keeps_a_dirty_one() {
    let test = "archive_removes_a_clean_worktree_and_keeps_a_dirty_one";
    let Some(_home) = private_home(test).await else {
        return;
    };
    let _serial = diagnostic_test_guard();
    for (is_dirty, status) in [
        (false, ManagedWorktreeCleanupStatus::Removed),
        (true, ManagedWorktreeCleanupStatus::RetainedDirty),
    ] {
        let (world, root) = ended_with_worktree(is_dirty).await;
        world.act(SessionAction::Archive).await.unwrap();
        let shown = world.shown().await.unwrap();
        assert_eq!(shown.session_state, Some(SessionState::Archived));
        assert_eq!(cleanup(&shown), status);
        assert_eq!(root.exists(), is_dirty);
    }
}

#[tokio::test]
async fn delete_names_the_worktree_it_kept_even_when_files_are_left() {
    let test = "delete_names_the_worktree_it_kept_even_when_files_are_left";
    let Some(_home) = private_home(test).await else {
        return;
    };
    let _serial = diagnostic_test_guard();
    for has_damage in [false, true] {
        let (world, root) = ended_with_worktree(true).await;
        if has_damage {
            let files = world.json(|metadata| metadata.root_path().join("recommendations"));
            std::fs::create_dir_all(&files).unwrap();
            std::fs::write(files.join("private.json"), "{").unwrap();
        }
        let kept = match world.act(SessionAction::Delete).await {
            Ok(SessionActionOutcome::PreservedWorktree(kept)) if !has_damage => kept,
            Err(SessionError::DeletionPending(Some(kept))) if has_damage => {
                let message = pending_deletion_message(Some(&kept));
                assert!(message.contains(&kept.preserved_worktree_path));
                kept
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(Path::new(&kept.preserved_worktree_path), root);
        assert!(!kept.reason.is_empty());
        assert!(root.join("unsaved.txt").exists());
    }
}

#[tokio::test]
async fn a_worktree_is_removed_on_request_unless_another_session_uses_it() {
    let test = "a_worktree_is_removed_on_request_unless_another_session_uses_it";
    let Some(_home) = private_home(test).await else {
        return;
    };
    let _serial = diagnostic_test_guard();
    let (world, root) = ended_with_worktree(false).await;
    let token = world.token().await;
    let mut other = test_session_info(
        "other",
        "Other",
        root.display().to_string(),
        "running",
        CREATED,
    );
    other.lifecycle = "alive".into();
    other.lifecycle_phase = "active".into();
    let (handle, _commands) = live_handle(other);
    let sessions = &world.state.sessions;
    sessions.lock().unwrap().insert("other".into(), handle);
    let refused = world.app().remove_managed_worktree(ID, &token).await;
    assert!(matches!(
        refused,
        Err(SessionError::ConflictWithMessage(why)) if why.contains("Another active session")
    ));
    let shown = world.shown().await.unwrap();
    assert_eq!(cleanup(&shown), ManagedWorktreeCleanupStatus::Active);
    assert!(root.exists());

    sessions.lock().unwrap().remove("other");
    let shown = world.app().remove_managed_worktree(ID, &token).await;
    let shown = shown.unwrap();
    assert_eq!(cleanup(&shown), ManagedWorktreeCleanupStatus::Removed);
    assert!(!root.exists());
    assert_ne!(shown.session_action_token.as_ref(), Some(&token));
    // Asking again with the new token changes nothing.
    let token = shown.session_action_token.unwrap();
    let again = world.app().remove_managed_worktree(ID, &token).await;
    assert_eq!(again.unwrap().session_action_token.unwrap(), token);
    let stale = world.app().remove_managed_worktree(ID, "stale").await;
    assert!(matches!(
        stale,
        Err(SessionError::ConflictWithMessage(CHANGED))
    ));
}

#[tokio::test]
async fn fenced_successor_actions_and_worktree_removal_refuse_before_removing_clean_worktree() {
    let test =
        "fenced_successor_actions_and_worktree_removal_refuse_before_removing_clean_worktree";
    let Some(_home) = private_home(test).await else {
        return;
    };
    let _serial = diagnostic_test_guard();
    let (world, root) = ended_with_worktree(false).await;
    assert!(root.exists());

    // Simulate an imported self-owned successor `.handover` fence.
    database(world.sql.as_ref().unwrap())
        .execute(
            "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
             VALUES (?1, ?1, 'successor', NULL, NULL)",
            [ID],
        )
        .unwrap();

    let token = world.token().await;
    for action in [SessionAction::Archive, SessionAction::Delete] {
        let refused = world.act_as(action, token.clone()).await;
        assert!(
            matches!(refused, Err(SessionError::ConflictWithMessage(_))),
            "{action:?} must be refused when fenced, got {refused:?}"
        );
        assert!(
            root.exists(),
            "{action:?} must not remove managed worktree before fence rejection"
        );
    }

    let forget_refused = world.app().forget_session(ID).await;
    assert!(matches!(
        forget_refused,
        Err(SessionError::ConflictWithMessage(_))
    ));
    assert!(root.exists());

    let remove_refused = world.app().remove_managed_worktree(ID, &token).await;
    assert!(matches!(
        remove_refused,
        Err(SessionError::ConflictWithMessage(_))
    ));
    assert!(
        root.exists(),
        "remove_managed_worktree must not delete checkout when fenced"
    );

    // Direct CapturedOrganization calls (such as retention or internal actions) must also refuse
    // before touching Git on disk.
    let writes = world.app().sql_writes().unwrap();
    let captured = writes.capture_organization(ID.into()).await.unwrap();
    assert!(captured.is_busy());
    assert!(captured.is_protected());
    assert!(matches!(
        captured.remove_worktree().await,
        Err(crate::session_store::StoreError::Conflict)
    ));
    assert!(root.exists());
}
