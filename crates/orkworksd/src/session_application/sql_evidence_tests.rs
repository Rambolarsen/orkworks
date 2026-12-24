//! Workflow evidence against an activated SQL workspace, where every legacy use of
//! the evidence files refuses once SQL has taken them over.
use super::*;
use crate::runtime::peon_runtime::{begin_test_attempt, diagnostic_test_guard};
use crate::session_application::sql_attention::tests::Fixture;
use crate::session_store::test_worker;
use crate::workflow_observations::{Impact, ObservationKind, WorkflowObservation};
use std::time::{Duration, Instant};

const SHOWN: &str = "error: port 5173 is already in use";

fn seen(evidence: &str) -> peon::PeonWorkflowObservation {
    peon::PeonWorkflowObservation {
        kind: ObservationKind::Obstacle,
        description: "The port is taken".into(),
        evidence: evidence.into(),
        problem_area: None,
        reported_impact: Impact::Low,
        confidence: 0.8,
    }
}

fn reported(description: &str) -> ObservationCandidate {
    ObservationCandidate {
        kind: ObservationKind::Obstacle,
        description: description.into(),
        evidence: "seen twice".into(),
        problem_area: None,
        reported_impact: Impact::Medium,
        confidence: None,
    }
}

impl Fixture {
    fn segment(&self, id: &str) -> PathBuf {
        let root = self.store.location().0;
        root.join(format!("workflow-observations/{id}.ndjson"))
    }

    fn range(&self, last_revision: u64) -> PeonObservationOutputRange {
        let runtime = self.application.live_runtime(self.id).unwrap();
        PeonObservationOutputRange {
            runtime_instance_id: runtime.runtime_instance_id,
            run_generation: runtime.run_generation,
            first_revision: 0,
            last_revision,
        }
    }

    async fn peon_saw(
        &self,
        view: &AttemptContextView,
        last_revision: u64,
        candidates: Vec<peon::PeonWorkflowObservation>,
    ) -> (bool, bool) {
        let range = self.range(last_revision);
        let (view, path) = (view.clone(), self._dir.path().to_path_buf());
        let work = move |app: SessionApplication| {
            let output = [SHOWN.to_owned()];
            let path = Some(path.as_path());
            app.record_peon_workflow_observations(path, &view, &range, &output, &candidates)
        };
        let result = self.blocking(work).await;
        (result.accepted_observation, result.output_range_completed)
    }

    async fn agent_reported(
        &self,
        id: &'static str,
        key: &'static str,
        description: &'static str,
    ) -> Result<RecordOutcome, WorkflowObservationPersistenceError> {
        self.blocking(move |app| {
            app.record_agent_workflow_observation(id, key, reported(description))
        })
        .await
    }

    async fn evidence(&self, id: &str) -> Result<Vec<WorkflowObservation>, ReadFailure> {
        let id = id.to_owned();
        self.blocking(move |app| app.get_session_workflow_observations(&id))
            .await
    }

    /// Another operation of this workspace that uses the evidence files.
    fn busy_files(&self) -> crate::workflow_observations::SqlCandidate {
        let workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        let lease = ws.lease.as_ref().unwrap();
        ws.workflow_observations.sql_candidate(lease).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_files_too_large_to_read_in_time_do_not_hold_peon_back() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence-large", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime);
    let (range, path) = (f.range(1), f._dir.path().to_path_buf());
    let work = move |app: SessionApplication| {
        crate::workflow_observations::sql_origin::test_after_scan(|| {
            std::thread::sleep(Duration::from_millis(2100))
        });
        let (output, seen) = ([SHOWN.to_owned()], [seen("port 5173")]);
        app.record_peon_workflow_observations(Some(&path), &view, &range, &output, &seen)
    };
    let result = f.blocking(work).await;
    assert!(result.output_range_completed && !result.accepted_observation);
    assert!(!f.segment(f.id).exists());
}

const SAVED: (bool, bool) = (true, true);
const TRY_AGAIN: (bool, bool) = (false, false);
const MOVE_ON: (bool, bool) = (false, true);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_sessions_evidence_is_saved_once_and_can_be_read() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime);
    assert_eq!(f.evidence(f.id).await, Ok(vec![]));

    let candidates = vec![seen("not in the output"), seen("port 5173")];
    assert_eq!(f.peon_saw(&view, 1, candidates.clone()).await, SAVED);
    assert_eq!(f.peon_saw(&view, 1, candidates).await, MOVE_ON);
    let Ok(RecordOutcome::Accepted(accepted)) = f.agent_reported(f.id, "a", "Slow tests").await
    else {
        panic!("the report was not accepted");
    };
    let again = f.agent_reported(f.id, "a", "Slow tests").await;
    assert!(
        matches!(again, Ok(RecordOutcome::Duplicate { observation_id, .. }) if observation_id == accepted.id)
    );
    assert!(matches!(
        f.agent_reported(f.id, "a", "Another report").await,
        Err(WorkflowObservationPersistenceError::Record(
            RecordError::IdempotencyConflict
        ))
    ));
    assert!(matches!(
        f.agent_reported("sql-evidence-unknown", "a", "Slow tests")
            .await,
        Err(WorkflowObservationPersistenceError::SessionNotInWorkspace)
    ));

    let saved = f.evidence(f.id).await.unwrap();
    let shown: Vec<_> = saved.iter().map(|o| o.evidence.as_str()).collect();
    assert_eq!(shown, ["port 5173", "seen twice"]);
    assert_eq!(saved[1], accepted);
    assert_eq!(f.evidence("sql-evidence-unknown").await, Ok(vec![]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_session_keeps_its_evidence_and_damage_elsewhere_does_not_hide_it() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence-ended", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime);
    f.agent_reported(f.id, "a", "Slow tests").await.unwrap();
    std::fs::write(f.segment("damaged"), "not evidence\n").unwrap();
    // New evidence needs every sequence number, so it cannot be saved, but Peon
    // must not stay on this output for good.
    let candidates = vec![seen("port 5173")];
    assert_eq!(f.peon_saw(&view, 1, candidates).await, MOVE_ON);
    assert!(matches!(
        f.agent_reported(f.id, "b", "Slow tests").await,
        Err(WorkflowObservationPersistenceError::Record(
            RecordError::PersistFailed
        ))
    ));

    f.state.sessions.lock().unwrap().remove(f.id);
    assert_eq!(f.evidence(f.id).await.unwrap().len(), 1);
    std::fs::write(f.segment(f.id), "not evidence\n").unwrap();
    assert_eq!(f.evidence(f.id).await, Err(ReadFailure::Unavailable));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_waits_for_another_sessions_turn_with_the_files() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence-busy", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime);
    let held = f.busy_files();
    let release = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(held);
    };
    let (saved, ()) = tokio::join!(f.peon_saw(&view, 1, vec![seen("port 5173")]), release);
    assert_eq!(saved, SAVED);

    let held = f.busy_files();
    let (saved, read, report) = tokio::join!(
        f.peon_saw(&view, 2, vec![seen("port 5173")]),
        f.evidence(f.id),
        f.agent_reported(f.id, "a", "Slow tests"),
    );
    assert_eq!((saved, read), (TRY_AGAIN, Err(ReadFailure::Unavailable)));
    assert!(matches!(
        report,
        Err(WorkflowObservationPersistenceError::Unavailable)
    ));
    drop(held);
    assert_eq!(f.evidence(f.id).await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_store_fails_evidence_without_holding_any_guard() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence-stalled", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime);
    let held = test_worker::pause(&f.store);
    let started = Instant::now();
    let probe = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(f.state.workspace.try_lock().unwrap());
        drop(f.state.sessions.try_lock().unwrap());
    };
    let shown = crate::runtime::terminal_http::get_session_workflow_observations(
        axum::extract::State(f.state.clone()),
        axum::extract::Path(f.id.to_owned()),
    );
    let (saved, read, shown, ()) = tokio::join!(
        f.peon_saw(&view, 1, vec![seen("port 5173")]),
        f.evidence(f.id),
        shown,
        probe,
    );
    let shown = axum::response::IntoResponse::into_response(shown);
    assert_eq!(shown.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!((saved, read), (TRY_AGAIN, Err(ReadFailure::Unavailable)));
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(held);
    let candidates = vec![seen("port 5173")];
    assert_eq!(f.peon_saw(&view, 1, candidates).await, SAVED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_of_an_overtaken_attempt_or_replaced_workspace_is_not_saved() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-evidence-overtaken", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) = begin_test_attempt(&f.state, f.id, runtime.clone());
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let overtake = async {
        while f.places() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let newer = begin_test_attempt(&f.state, f.id, runtime);
        drop(lane);
        newer
    };
    let (saved, (_newer, view)) =
        tokio::join!(f.peon_saw(&view, 1, vec![seen("port 5173")]), overtake);
    assert_eq!(saved, MOVE_ON);
    assert!(!f.segment(f.id).exists());

    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let switch = async {
        while f.places() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let left = f.state.workspace.lock().unwrap().take();
        drop(lane);
        left
    };
    let (saved, left) = tokio::join!(f.peon_saw(&view, 1, vec![seen("port 5173")]), switch);
    assert_eq!(saved, MOVE_ON);
    assert!(left.is_some() && !f.segment(f.id).exists());
}
