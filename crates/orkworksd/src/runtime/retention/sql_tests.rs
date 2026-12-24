//! The same cases against both stores, then what only SQLite can do. The pass runs with
//! a later time than the wall clock, so nothing has to be backdated.
use super::super::{
    auto_archive_warning_lead_time, observation_spam_cleanup_once, retention_cleanup_once,
    retention_cleanup_once_with_close_wait,
};
use super::*;
use crate::runtime::peon_runtime::diagnostic_test_guard;
use crate::session_application::sql_actions_fixture::{
    database, ended_with_worktree, home_for, World, ID,
};
use crate::session_application::sql_writes::evidence::Evidence;
use crate::session_archive::{ManagedWorktreeCleanupStatus, SessionState};
use crate::taskmaster::RecommendationStatus;
use crate::test_support::test_recommendation_with_evidence_ids;
use crate::workflow_observations::{
    Impact, ObservationCandidate, ObservationKind, ObservationOrigin, RecordOutcome,
};

const ARCHIVE_DAYS: u32 = 7;
const DELETE_DAYS: u32 = 30;

async fn settings(world: &World, archive: u32, idle: bool, delete: u32) {
    let mut config = world.state.retention_config.write().await;
    config.auto_archive_after_days = archive;
    config.auto_archive_active_sessions = idle;
    config.delete_archived_after_days = delete;
    config.applied = true;
}

fn in_days(days: i64) -> DateTime<Utc> {
    Utc::now() + chrono::Duration::days(days)
}

async fn state(world: &World) -> Option<SessionState> {
    world.shown().await.and_then(|shown| shown.session_state)
}

async fn set_saved(world: &World, field: &str, value: &str) {
    if let Some(fixture) = &world.sql {
        let document = "UPDATE sessions SET metadata=json_set(metadata,'$.'||?1,?2)";
        database(fixture).execute(document, [field, value]).unwrap();
        if field == "lastActivity" {
            let index = "UPDATE sessions SET retention_at=unixepoch(?1)*1000000";
            database(fixture).execute(index, [value]).unwrap();
        }
        return;
    }
    world.json(|metadata| {
        let mut record = metadata.read_session(ID).unwrap();
        match field {
            "lastActivity" => record.last_activity = value.into(),
            "observedStatus" => record.observed_status = Some(value.into()),
            other => panic!("{other}"),
        }
        metadata.write_session(&record);
    });
}

/// What keeps a closed or archived session from being taken.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Obstacle {
    Nothing,
    TooRecent,
    NotApplied,
    TurnedOff,
    Favorite,
    RecordedAsRunning,
    TrackedProcess,
    TerminalAttached,
    Resuming,
    AnotherAction,
}

const OBSTACLES: [Obstacle; 10] = [
    Obstacle::Nothing,
    Obstacle::TooRecent,
    Obstacle::NotApplied,
    Obstacle::TurnedOff,
    Obstacle::Favorite,
    Obstacle::RecordedAsRunning,
    Obstacle::TrackedProcess,
    Obstacle::TerminalAttached,
    Obstacle::Resuming,
    Obstacle::AnotherAction,
];

/// The state after one pass over a session that meets `obstacle`.
async fn after_pass(world: &World, obstacle: Obstacle, stage: RetentionStage) -> String {
    let (archive, delete) = match stage {
        _ if obstacle == Obstacle::TurnedOff => (0, 0),
        RetentionStage::Archive => (ARCHIVE_DAYS, 0),
        RetentionStage::Delete => (0, DELETE_DAYS),
    };
    settings(world, archive, false, delete).await;
    let mut held = None;
    match obstacle {
        Obstacle::NotApplied => world.state.retention_config.write().await.applied = false,
        Obstacle::Favorite => {
            world.act(SessionAction::Favorite).await.unwrap();
        }
        Obstacle::RecordedAsRunning => world.set_record_running(true).await,
        Obstacle::TrackedProcess => {
            let mut pids = world.state.session_pids.lock().unwrap();
            pids.insert(ID.into(), 1);
        }
        Obstacle::TerminalAttached | Obstacle::Resuming => {
            let mut sessions = world.state.sessions.lock().unwrap();
            let handle = sessions.get_mut(ID).unwrap();
            handle.terminal_attached = obstacle == Obstacle::TerminalAttached;
            handle.resume_in_progress = obstacle == Obstacle::Resuming;
        }
        Obstacle::AnotherAction => {
            held = world.json(|metadata| metadata.organization.reserve(ID));
        }
        _ => {}
    }
    let days = if obstacle == Obstacle::TooRecent {
        1
    } else {
        40
    };
    retention_cleanup_once(&world.state, in_days(days)).await;
    drop(held);
    if obstacle == Obstacle::RecordedAsRunning {
        world.set_record_running(false).await;
    }
    format!("{:?} known={}", state(world).await, world.is_known())
}

#[tokio::test]
async fn a_closed_session_is_archived_only_when_json_would() {
    let _serial = diagnostic_test_guard();
    for obstacle in OBSTACLES {
        let mut seen = Vec::new();
        for in_sql in [false, true] {
            let world = World::ended(in_sql).await;
            seen.push(after_pass(&world, obstacle, RetentionStage::Archive).await);
        }
        assert_eq!(seen[0], seen[1], "{obstacle:?}");
        let is_archived = seen[1].contains("Archived");
        assert_eq!(is_archived, obstacle == Obstacle::Nothing, "{obstacle:?}");
    }
}

#[tokio::test]
async fn an_archived_session_is_deleted_only_when_json_would() {
    let _serial = diagnostic_test_guard();
    for obstacle in OBSTACLES {
        let mut seen = Vec::new();
        for in_sql in [false, true] {
            let world = World::ended(in_sql).await;
            world.act(SessionAction::Archive).await.unwrap();
            seen.push(after_pass(&world, obstacle, RetentionStage::Delete).await);
            if let Some(fixture) = &world.sql {
                let is_gone = fixture.store.get(ID.into()).await.unwrap().is_none();
                assert_eq!(is_gone, obstacle == Obstacle::Nothing, "{obstacle:?}");
                assert_eq!(fixture.events().is_empty(), is_gone);
                let left = fixture.store.pending_deletions(None, 10).await.unwrap();
                assert!(left.jobs.is_empty());
            }
        }
        assert_eq!(seen[0], seen[1], "{obstacle:?}");
        let is_deleted = seen[1] == "None known=false";
        assert_eq!(
            is_deleted,
            obstacle == Obstacle::Nothing,
            "{obstacle:?}: {}",
            seen[1]
        );
    }
}

#[tokio::test]
async fn an_unusable_activity_time_or_a_recent_restore_keeps_a_closed_session() {
    let _serial = diagnostic_test_guard();
    let old = in_days(-40).to_rfc3339();
    let future = in_days(40).to_rfc3339();
    for (last_activity, is_restored, expected) in [
        (old.as_str(), false, SessionState::Archived),
        (old.as_str(), true, SessionState::Closed),
        (future.as_str(), false, SessionState::Closed),
        ("yesterday", false, SessionState::Closed),
    ] {
        for in_sql in [false, true] {
            let world = World::ended(in_sql).await;
            if is_restored {
                world.act(SessionAction::Archive).await.unwrap();
                world.act(SessionAction::Restore).await.unwrap();
            }
            set_saved(&world, "lastActivity", last_activity).await;
            settings(&world, ARCHIVE_DAYS, false, 0).await;
            retention_cleanup_once(&world.state, Utc::now()).await;
            let context = format!("{last_activity} restored={is_restored} in_sql={in_sql}");
            assert_eq!(state(&world).await, Some(expected), "{context}");
        }
    }
}

#[tokio::test]
async fn an_unreadable_record_is_never_archived_or_deleted() {
    let _serial = diagnostic_test_guard();
    for damage in [
        "UPDATE organization SET revision='not a number'",
        "UPDATE organization SET archived_at='yesterday'",
        "UPDATE organization SET choice='closed'",
        "UPDATE sessions SET favorited=1",
        "UPDATE sessions SET metadata=json_set(metadata,'$.lifecycle','lost')",
    ] {
        let world = World::ended(true).await;
        world.act(SessionAction::Archive).await.unwrap();
        settings(&world, ARCHIVE_DAYS, false, DELETE_DAYS).await;
        let fixture = world.sql.as_ref().unwrap();
        database(fixture).execute_batch(damage).unwrap();
        let rows = "SELECT (SELECT count(*) FROM sessions WHERE deleted=0),(SELECT group_concat(id||choice||revision) FROM organization)";
        let saved = || {
            let read = |row: &rusqlite::Row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?));
            database(fixture).query_row(rows, [], read).unwrap()
        };
        let before = saved();
        retention_cleanup_once(&world.state, in_days(40)).await;
        assert_eq!(saved(), before, "{damage}");
        assert!(world.is_known());
    }
}

#[tokio::test]
async fn a_store_that_does_not_answer_ends_the_pass() {
    let _serial = diagnostic_test_guard();
    let world = World::ended(true).await;
    settings(&world, ARCHIVE_DAYS, true, 0).await;
    let db = database(world.sql.as_ref().unwrap());
    db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    retention_cleanup_once(&world.state, in_days(40)).await;
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(state(&world).await, Some(SessionState::Closed));
    retention_cleanup_once(&world.state, in_days(40)).await;
    assert_eq!(state(&world).await, Some(SessionState::Archived));
}

fn warned(world: &World) -> Option<DateTime<Utc>> {
    let sessions = world.state.sessions.lock().unwrap();
    let runtime = &sessions.get(ID)?.runtime;
    runtime.auto_archive_warned_at
}

fn killed(world: &World) -> tokio::sync::watch::Receiver<bool> {
    let sessions = world.state.sessions.lock().unwrap();
    sessions[ID].kill_tx.subscribe()
}

#[tokio::test]
async fn an_idle_session_is_warned_then_closed_then_archived_in_both_stores() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let mut world = World::live(in_sql).await;
        settings(&world, ARCHIVE_DAYS, true, 0).await;
        let mut killed = killed(&world);
        retention_cleanup_once(&world.state, in_days(1)).await;
        assert_eq!(warned(&world), None);
        let first = in_days(20);
        retention_cleanup_once(&world.state, first).await;
        assert_eq!(warned(&world), Some(first));
        let minute = chrono::Duration::minutes(5);
        retention_cleanup_once(&world.state, first + minute).await;
        assert!(!*killed.borrow(), "stopped before the warning ran out");

        // The host did not sleep: only the last pass counts for that.
        let due = first + auto_archive_warning_lead_time(ARCHIVE_DAYS);
        world.state.retention_config.write().await.last_tick_at = Some(due);
        let state = world.state.clone();
        let pass = tokio::spawn(async move { retention_cleanup_once(&state, due).await });
        killed.changed().await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!pass.is_finished(), "archived before the session ended");
        world.end().await;
        pass.await.unwrap();
        assert_eq!(
            super::tests::state(&world).await,
            Some(SessionState::Archived)
        );
        assert_eq!(warned(&world), None);
    }
}

#[tokio::test]
async fn a_warning_is_taken_back_when_the_session_is_protected_or_works_again() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        for change in ["working record", "working", "typing", "ending", "favorite"] {
            let world = World::live(in_sql).await;
            settings(&world, ARCHIVE_DAYS, true, 0).await;
            let first = in_days(20);
            retention_cleanup_once(&world.state, first).await;
            assert!(warned(&world).is_some());
            let killed = killed(&world);
            match change {
                "working record" => set_saved(&world, "observedStatus", "working").await,
                "favorite" => {
                    world.act(SessionAction::Favorite).await.unwrap();
                }
                change => {
                    let mut sessions = world.state.sessions.lock().unwrap();
                    let handle = sessions.get_mut(ID).unwrap();
                    match change {
                        "working" => handle.info.observed_status = Some("working".into()),
                        "typing" => handle.runtime.last_interactive_at = first,
                        _ => handle.info.lifecycle_phase = "ending".into(),
                    }
                }
            }
            let due = first + chrono::Duration::days(2);
            world.state.retention_config.write().await.last_tick_at = Some(due);
            retention_cleanup_once(&world.state, due).await;
            assert!(!*killed.borrow(), "{change} in_sql={in_sql}");
            // JSON and SQL agree on a new warning too: only typing restarts the time.
            assert_eq!(warned(&world), None, "{change} in_sql={in_sql}");
        }
    }
}

#[tokio::test]
async fn a_session_that_closes_too_late_is_archived_by_a_later_pass() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let mut world = World::live(in_sql).await;
        settings(&world, ARCHIVE_DAYS, true, 0).await;
        let first = in_days(20);
        retention_cleanup_once(&world.state, first).await;
        let due = first + chrono::Duration::days(2);
        world.state.retention_config.write().await.last_tick_at = Some(due);
        let killed = killed(&world);
        let wait = Duration::from_millis(60);
        retention_cleanup_once_with_close_wait(&world.state, due, wait).await;
        assert!(*killed.borrow());
        world.end().await;
        assert_eq!(state(&world).await, Some(SessionState::Closed));
        assert!(!world.json(|metadata| metadata.organization.pending(ID)));
        retention_cleanup_once(&world.state, due).await;
        assert_eq!(state(&world).await, Some(SessionState::Archived));
    }
}

#[tokio::test]
async fn a_session_that_stops_being_idle_at_the_last_moment_is_not_stopped() {
    let _serial = diagnostic_test_guard();
    let world = World::live(true).await;
    let writes = world.app().sql_writes().unwrap();
    let killed = killed(&world);
    let captured = writes.capture_organization(ID.into()).await.unwrap();
    let refused = captured.archive_running(Duration::from_secs(1), |_| false);
    assert!(matches!(refused.await, Err(StoreError::Conflict)));
    assert!(!*killed.borrow());
    assert_eq!(state(&world).await, Some(SessionState::Active));
    assert!(!world.json(|metadata| metadata.organization.pending(ID)));
}

#[tokio::test]
async fn a_kept_worktree_is_archived_with_its_session_and_stops_the_deletion() {
    let name = "runtime::retention::sql::tests::a_kept_worktree_is_archived_with_its_session_and_stops_the_deletion";
    if home_for(name, "sql_tests.rs").await.is_none() {
        return;
    }
    let _serial = diagnostic_test_guard();
    for is_dirty in [false, true] {
        let (world, root) = ended_with_worktree(is_dirty).await;
        settings(&world, ARCHIVE_DAYS, false, 0).await;
        retention_cleanup_once(&world.state, in_days(40)).await;
        let shown = world.shown().await.unwrap();
        assert_eq!(shown.session_state, Some(SessionState::Archived));
        let expected = match is_dirty {
            true => ManagedWorktreeCleanupStatus::RetainedDirty,
            false => ManagedWorktreeCleanupStatus::Removed,
        };
        assert_eq!(shown.managed_worktree.unwrap().cleanup_status, expected);
        settings(&world, 0, false, DELETE_DAYS).await;
        retention_cleanup_once(&world.state, in_days(40)).await;
        assert_eq!(state(&world).await.is_some(), is_dirty);
        assert_eq!(root.join("unsaved.txt").exists(), is_dirty);
    }
}

fn hit(description: &str, evidence: usize) -> ObservationCandidate {
    ObservationCandidate {
        kind: ObservationKind::Obstacle,
        description: description.into(),
        evidence: format!("evidence {evidence}"),
        problem_area: None,
        reported_impact: Impact::Medium,
        confidence: Some(0.8),
    }
}

/// Saves one Peon hit and returns its ID.
async fn see(world: &World, description: &'static str, index: usize) -> String {
    let key = format!("{description}-{index}");
    let candidate = hit(description, index);
    let outcome = match &world.sql {
        None => {
            let workspace = world.state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().workflow_observations;
            store.record_observation(ID, ObservationOrigin::Peon, &key, candidate)
        }
        Some(fixture) => {
            let evidence = vec![Evidence {
                origin: ObservationOrigin::Peon,
                key,
                candidate,
            }];
            let save = move |app: crate::session_application::SessionApplication| {
                let writes = app.sql_writes().unwrap();
                writes.record_evidence(ID, evidence, |_| true).unwrap()
            };
            Ok(fixture.blocking(save).await.pop().unwrap().unwrap())
        }
    };
    match outcome.unwrap() {
        RecordOutcome::Accepted(saved) => saved.id,
        RecordOutcome::Duplicate { observation_id, .. } => format!("again {observation_id}"),
    }
}

async fn evidence(world: &World) -> Vec<String> {
    let app = world.app();
    let read = move || app.get_session_workflow_observations(ID).unwrap();
    let saved = tokio::task::spawn_blocking(read).await.unwrap();
    saved.into_iter().map(|saved| saved.id).collect()
}

async fn trim(world: &World) -> Vec<String> {
    let state = world.state.clone();
    let pass = move || observation_spam_cleanup_once(state, Utc::now());
    tokio::task::spawn_blocking(pass).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_evidence_is_trimmed_and_cited_evidence_stays_in_both_stores() {
    let _serial = diagnostic_test_guard();
    for in_sql in [false, true] {
        let world = World::live(in_sql).await;
        if let Some(fixture) = &world.sql {
            fixture.take_over_recommendations();
        }
        let mut port = Vec::new();
        for index in 0..5 {
            port.push(see(&world, "The port is taken", index).await);
        }
        let other = see(&world, "The tests are slow", 0).await;
        for (id, cited, status) in [
            ("accepted", 1, RecommendationStatus::Accepted),
            ("proposed", 2, RecommendationStatus::Proposed),
        ] {
            let cited = vec![port[cited].clone()];
            let card = test_recommendation_with_evidence_ids(id, cited, status);
            let workspace = world.state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().recommendation_store;
            store.put(&card).unwrap();
        }
        let mut removed = trim(&world).await;
        let mut expected = vec![port[2].clone(), port[3].clone()];
        removed.sort();
        expected.sort();
        assert_eq!(removed, expected, "in_sql={in_sql}");
        let kept = [&port[0], &port[1], &port[4], &other].map(String::clone);
        assert_eq!(evidence(&world).await, kept);
        assert!(trim(&world).await.is_empty());

        // A producer that repeats itself still gets the answer from before.
        let again = see(&world, "The port is taken", 2).await;
        assert_eq!(again, format!("again {}", port[2]));
        let next = see(&world, "The port is taken", 5).await;
        assert_eq!(evidence(&world).await.last(), Some(&next));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trim_that_fails_leaves_the_evidence_as_it_was() {
    let _serial = diagnostic_test_guard();
    let world = World::live(true).await;
    let fixture = world.sql.as_ref().unwrap();
    fixture.take_over_recommendations();
    for index in 0..4 {
        see(&world, "The port is taken", index).await;
    }
    let before = evidence(&world).await;
    let root = fixture.store.location().0.to_path_buf();
    // Without the recommendations nobody knows which evidence they cite.
    let card = root.join("recommendations/damaged.json");
    std::fs::write(&card, "{").unwrap();
    assert!(trim(&world).await.is_empty());
    std::fs::remove_file(&card).unwrap();
    let foreign = root.join("workflow-observations/other.ndjson");
    std::fs::write(&foreign, "not evidence\n").unwrap();
    assert!(trim(&world).await.is_empty());
    std::fs::remove_file(&foreign).unwrap();
    assert_eq!(evidence(&world).await, before);
    assert_eq!(trim(&world).await.len(), 2);
}
