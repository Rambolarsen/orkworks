//! The session list of an activated SQL workspace.
use super::super::{LocationInputs, SessionProjection};
use super::*;
use crate::runtime::peon_runtime::{begin_test_attempt, diagnostic_test_guard};
use crate::session_application::sql_fixture::{live_handle, Fixture};
use crate::session_archive::SessionState;
use crate::session_store::test_worker;
use crate::workflow_observations::{Impact, ObservationCandidate, ObservationKind};
use std::time::Duration;

const OTHER: &str = "sql-list-other";

impl Fixture {
    async fn listed(&self) -> Result<Vec<SessionInfo>, ProjectionError> {
        let state = self.state.clone();
        let list = move || SessionProjection::new(state).list_with_transient_retries();
        tokio::task::spawn_blocking(list).await.unwrap()
    }

    /// A second saved session at the same place, running if `is_live`.
    async fn add_other(&self, is_live: bool) {
        let mut record = self.record().await;
        record.id = OTHER.into();
        record.label = "Another task".into();
        self.store
            .create(serde_json::to_value(&record).unwrap())
            .await
            .unwrap();
        if is_live {
            let mut info = self.live(|handle| handle.info.clone());
            info.id = OTHER.into();
            let (handle, _) = live_handle(info);
            let mut sessions = self.state.sessions.lock().unwrap();
            sessions.insert(OTHER.into(), handle);
        }
    }

    fn files_in_use(&self) -> crate::workflow_observations::SqlCandidate {
        let workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        let lease = ws.lease.as_ref().unwrap();
        ws.workflow_observations.sql_candidate(lease).unwrap()
    }

    async fn add_evidence(&self, key: &'static str) -> bool {
        let id = self.id;
        let evidence = ObservationCandidate {
            kind: ObservationKind::Obstacle,
            description: "The setup blocks progress".into(),
            evidence: format!("{key} failure"),
            problem_area: None,
            reported_impact: Impact::Medium,
            confidence: None,
        };
        self.blocking(move |app| app.record_agent_workflow_observation(id, key, evidence))
            .await
            .is_ok()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_sessions_are_listed_with_their_saved_records() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list", "generic", None).await;
    f.add_other(false).await;
    f.report_summary("Fixing the login").await;
    let rows = f.listed().await.unwrap();
    // The other session has no runtime; the paged history shows it.
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].id.as_str(), rows[0].status.as_str()),
        (f.id, "running")
    );
    assert_eq!(rows[0].summary.as_deref(), Some("Fixing the login"));
    let organization = &rows[0].organization;
    assert_eq!(organization.session_state, Some(SessionState::Active));
    assert!(organization.session_action_token.is_some());
    assert!(organization.session_state_error.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_sessions_in_one_dirty_worktree_are_warned() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-conflict", "generic", None).await;
    git2::Repository::init(f._dir.path()).unwrap();
    std::fs::write(f._dir.path().join("changed.txt"), "edit").unwrap();
    f.add_other(false).await;
    assert!(f.listed().await.unwrap()[0].conflict_warning.is_none());
    let info = f.live(|handle| {
        let mut info = handle.info.clone();
        info.id = OTHER.into();
        info
    });
    let (handle, _commands) = live_handle(info);
    f.state
        .sessions
        .lock()
        .unwrap()
        .insert(OTHER.into(), handle);
    let rows = f.listed().await.unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(
            row.conflict_warning.as_deref(),
            Some("2 sessions in this dirty workspace")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_store_is_an_error_and_holds_no_guard() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-stalled", "generic", None).await;
    let held = test_worker::pause(&f.store);
    let probe = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(f.state.workspace.try_lock().unwrap());
        drop(f.state.sessions.try_lock().unwrap());
    };
    let (listed, ()) = tokio::join!(f.listed(), probe);
    assert!(matches!(listed, Err(ProjectionError::Io(_))));
    drop(held);
    assert_eq!(f.listed().await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observations_are_counted_only_when_evidence_changed() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-count", "generic", None).await;
    let runtime = f.live(|handle| handle.runtime.identity());
    let _attempt = begin_test_attempt(&f.state, f.id, runtime);
    let count = |rows: Vec<SessionInfo>| {
        let diagnostics = rows[0].peon_diagnostics.clone();
        diagnostics.unwrap().observation_count
    };
    assert!(f.add_evidence("first").await);
    assert_eq!(count(f.listed().await.unwrap()), Some(1));
    {
        // Someone else uses the files; an unchanged count does not need them.
        let _busy = f.files_in_use();
        let started = std::time::Instant::now();
        assert_eq!(count(f.listed().await.unwrap()), Some(1));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    assert!(f.add_evidence("second").await);
    assert_eq!(count(f.listed().await.unwrap()), Some(2));
    {
        // Files in use after a change: the next list tries again.
        assert!(f.add_evidence("third").await);
        let _busy = f.files_in_use();
        assert_eq!(count(f.listed().await.unwrap()), Some(2));
    }
    assert_eq!(count(f.listed().await.unwrap()), Some(3));
    // A damaged file shows no count, and the sessions are still listed.
    let root = f.store.location().0.to_owned();
    let path = root.join(format!("workflow-observations/{}.ndjson", f.id));
    std::fs::write(path, "damaged\n").unwrap();
    assert!(!f.add_evidence("fourth").await);
    assert_eq!(count(f.listed().await.unwrap()), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_started_after_the_read_is_not_listed_without_its_record() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-late", "generic", None).await;
    let state = f.state.clone();
    let read = tokio::task::spawn_blocking(move || SavedSessions::read(&state, None));
    let saved = read.await.unwrap().unwrap().unwrap();
    f.add_other(true).await;
    let live: Vec<_> = {
        let sessions = f.state.sessions.lock().unwrap();
        sessions
            .values()
            .map(|handle| handle.info.clone())
            .collect()
    };
    assert!(matches!(
        saved.records_of(&live),
        Err(ProjectionError::SessionLocationChanged)
    ));
    assert_eq!(f.listed().await.unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_organization_is_unavailable_on_its_own_row_only() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-damaged", "generic", None).await;
    f.add_other(true).await;
    let created = f.live(|handle| handle.info.created_at.clone());
    let path = f.store.location().0.join("session-store/v1.sqlite");
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute(
        "INSERT INTO organization
         (id, created_at, choice, revision, changed_at, favorited, managed_worktree)
         VALUES (?1, ?2, 'closed', 'one', ?2, 0, '[]')",
        [f.id, created.as_str()],
    )
    .unwrap();
    let rows = f.listed().await.unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let is_damaged = row.id == f.id;
        assert_eq!(row.organization.session_state_error.is_some(), is_damaged);
        assert_eq!(row.organization.session_action_token.is_none(), is_damaged);
    }
}

/// Its handle stays in memory, and still tells that the tool is at its limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_session_leaves_the_list_but_its_usage_limit_counts() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-ended", "opencode", None).await;
    f.add_other(true).await;
    f.live(|handle| {
        handle.output_buffer.push("usage limit reached".into());
        handle.capacity.record_output(1, 20);
    });
    assert_eq!(f.listed().await.unwrap().len(), 2);
    f.live(|handle| {
        handle.info.lifecycle = "dead".into();
        handle.info.lifecycle_phase = "ended".into();
    });
    let mut sessions = f.state.sessions.lock().unwrap();
    sessions.refresh_live_membership(f.id);
    drop(sessions);
    let rows = f.listed().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, OTHER);
    assert_eq!(rows[0].at_usage_limit, Some(true));
    assert_eq!(rows[0].usage_limit_inherited, Some(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_action_tokens_are_settled_after_the_fence() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-token", "generic", None).await;
    let state = f.state.clone();
    let list = move || {
        let mut tokens = Vec::new();
        for settled in [1, 0] {
            let rows = SessionProjection::new(state.clone()).list().unwrap();
            let count = super::super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.get());
            assert_eq!(count, settled);
            tokens.push(rows[0].organization.session_action_token.clone().unwrap());
        }
        assert_eq!(tokens[0], tokens[1]);
    };
    tokio::task::spawn_blocking(list).await.unwrap();
}

/// An error would end the update stream of every connected client.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_started_during_a_stream_refresh_is_retried() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-stream", "generic", None).await;
    let held = test_worker::pause(&f.store);
    let state = f.state.clone();
    let project = move || SessionProjection::new(state).stream_projection(false);
    let refresh = tokio::task::spawn_blocking(project);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut info = f.live(|handle| handle.info.clone());
    info.id = OTHER.into();
    let (handle, _commands) = live_handle(info);
    let mut sessions = f.state.sessions.lock().unwrap();
    sessions.insert(OTHER.into(), handle);
    drop(sessions);
    drop(held);
    assert_eq!(refresh.await.unwrap().unwrap().infos.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn captured_locations_are_checked_against_the_live_sessions() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-moved", "generic", None).await;
    let state = f.state.clone();
    let prepare = move || SessionProjection::new(state).stream_projection(false);
    let prepared = tokio::task::spawn_blocking(prepare).await.unwrap().unwrap();
    assert!(LocationInputs::matches_captured(
        &f.state,
        &prepared.locations
    ));
    f.live(|handle| handle.info.cwd.push_str("/elsewhere"));
    assert!(!LocationInputs::matches_captured(
        &f.state,
        &prepared.locations
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_selected_past_session_is_listed_with_its_place() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-list-selected", "generic", None).await;
    git2::Repository::init(f._dir.path()).unwrap();
    f.add_other(false).await;
    let listed = |id: &'static str| {
        let projection = SessionProjection::new(f.state.clone()).with_selected(Some(id.into()));
        async move {
            let list = move || projection.list_with_transient_retries();
            tokio::task::spawn_blocking(list).await.unwrap().unwrap()
        }
    };

    let rows = listed(OTHER).await;
    assert_eq!(rows.len(), 2);
    let past = rows.iter().find(|row| row.id == OTHER).unwrap();
    assert_eq!(past.label, "Another task");
    assert_eq!(
        past.memory_state,
        crate::session_types::MemoryState::Remembered
    );
    assert!(past.plan_documents.is_some());
    // A running session is already there.
    assert_eq!(listed(f.id).await.len(), 1);

    // An ended session that is still in memory shows its saved record once.
    f.live(|handle| handle.info.lifecycle_phase = "ended".into());
    let rows = listed(f.id).await;
    assert_eq!(rows.len(), 1);
}
