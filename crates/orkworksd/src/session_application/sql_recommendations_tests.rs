//! Taskmaster against a SQL workspace whose recommendation files SQL has taken over.
use super::*;
use crate::runtime::peon_runtime::diagnostic_test_guard;
use crate::runtime::session_runtime::RuntimeCommand;
use crate::runtime::terminal_runtime::{clear_workflow_report_token, set_workflow_report_token};
use crate::session_application::sql_attention::tests::{live_handle, Fixture};
use crate::session_application::sql_writes::leased_recommendations;
use crate::session_store::test_worker;
use crate::taskmaster::store::RecommendationStore;
use crate::workflow_observations::{Impact, ObservationCandidate, ObservationKind};
use std::time::Duration;

impl Fixture {
    fn recommendations(&self) -> RecommendationStore {
        let workspace = self.state.workspace.lock().unwrap();
        workspace.as_ref().unwrap().recommendation_store.clone()
    }

    /// As opening an activated workspace does. The handle from before is returned.
    pub(crate) fn take_over_recommendations(&self) -> RecommendationStore {
        let mut workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        let root = ws.metadata.root_path();
        let opened = leased_recommendations(&root, ws.lease.as_ref().unwrap()).unwrap();
        std::mem::replace(&mut ws.recommendation_store, opened)
    }

    async fn report_twice(&self) {
        for key in ["first", "second"] {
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
                .unwrap();
        }
    }

    async fn evaluated(&self) -> Vec<Recommendation> {
        self.blocking(|app| app.refresh_workflow_recommendations())
            .await;
        self.recommendations().list().unwrap()
    }

    async fn accept(&self, id: &str) -> Result<Option<Recommendation>, RecommendationAcceptError> {
        self.application
            .accept_recommendation_with_packet(id, self.id, None, None)
            .await
    }

    fn history(&self) -> Vec<String> {
        let kinds = self.events().into_iter();
        kinds
            .map(|event| event["type"].as_str().unwrap().to_owned())
            .filter(|kind| kind.starts_with("taskmaster"))
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_becomes_a_recommendation_that_is_sent_and_completed() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-advice", "generic", None).await;
    let before = f.take_over_recommendations();
    f.report_twice().await;
    let proposals = f.evaluated().await;
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].source_session_ids, [f.id]);
    assert!(matches!(
        before.list(),
        Err(StoreError::SqlAuthorityRequired)
    ));

    let info = f.live(|handle| handle.info.clone());
    let (handle, mut commands) = live_handle(info);
    f.live(|live| *live = handle);
    let id = &proposals[0].id;
    let terminal = async {
        let Some(RuntimeCommand::Input { accepted, .. }) = commands.recv().await else {
            panic!("the prompt did not reach the terminal");
        };
        // Its reservation is saved, and the session's other writes can go on.
        assert_eq!(
            f.recommendations().get(id).unwrap().unwrap().status,
            RecommendationStatus::Executing
        );
        assert!(f.application.sql_writes().unwrap().try_turn(f.id).is_some());
        accepted.unwrap().send(Ok(())).unwrap();
    };
    let (sent, ()) = tokio::join!(f.accept(id), terminal);
    assert_eq!(
        sent.unwrap().unwrap().status,
        RecommendationStatus::Accepted
    );
    assert_eq!(f.history(), ["taskmaster_fix_requested"]);

    let (session, done) = (f.id, id.clone());
    let complete = move |app: SessionApplication| {
        app.complete_recommendation_with_packet(&done, session, Some("Fixed".into()), None)
    };
    let completed = f.blocking(complete).await.unwrap().unwrap();
    assert_eq!(completed.status, RecommendationStatus::Completed);
    assert_eq!(
        f.history(),
        ["taskmaster_fix_requested", "taskmaster_fix_completed"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_session_can_complete_a_proposal_it_verified() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-advice-indirect", "generic", None).await;
    f.take_over_recommendations();
    f.report_twice().await;
    let id = f.evaluated().await.remove(0).id;
    set_workflow_report_token(f.id, "token".into());
    let session = f.id;
    let complete = |token: &'static str| {
        let id = id.clone();
        f.blocking(move |app| {
            app.complete_indirect_recommendation(&id, session, token, Some("Fixed".into()))
        })
    };
    assert!(matches!(
        complete("other").await,
        Err(RecommendationCompleteError::Conflict)
    ));
    let held = test_worker::pause(&f.store);
    assert!(matches!(
        complete("token").await,
        Err(RecommendationCompleteError::Store(StoreError::Io(_)))
    ));
    drop(held);
    assert!(f.history().is_empty());
    let completed = complete("token").await.unwrap().unwrap();
    clear_workflow_report_token(f.id);
    assert_eq!(completed.status, RecommendationStatus::Completed);
    assert_eq!(f.history(), ["taskmaster_fix_completed"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_store_sends_nothing_and_leaves_the_recommendations_alone() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-advice-stalled", "generic", None).await;
    f.take_over_recommendations();
    f.report_twice().await;
    let proposed = f.evaluated().await;
    let held = test_worker::pause(&f.store);
    let probe = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(f.state.workspace.try_lock().unwrap());
        drop(f.state.sessions.try_lock().unwrap());
    };
    let (sent, evaluated, ()) = tokio::join!(f.accept(&proposed[0].id), f.evaluated(), probe);
    assert!(matches!(
        sent,
        Err(RecommendationAcceptError::Store(StoreError::Io(_)))
    ));
    assert_eq!(evaluated, proposed);
    drop(held);
    let unknown = f
        .application
        .accept_recommendation_with_packet(&proposed[0].id, "sql-advice-unknown", None, None)
        .await;
    assert!(matches!(
        unknown,
        Err(RecommendationAcceptError::SessionNotFound)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_of_a_session_that_is_gone_is_not_evaluated() {
    let _guard = diagnostic_test_guard();
    let f = Fixture::new("sql-advice-gone", "generic", None).await;
    f.take_over_recommendations();
    f.report_twice().await;
    let observed =
        || f.blocking(|app| crate::taskmaster::brain_analysis::captured_observations(&app.state));
    assert_eq!(observed().await, Ok(2));
    // Files of a session that SQL no longer holds, as an unfinished deletion leaves them.
    let database = f.store.location().0.join("session-store/v1.sqlite");
    let connection = rusqlite::Connection::open(database).unwrap();
    connection
        .pragma_update(None, "foreign_keys", false)
        .unwrap();
    connection
        .execute("DELETE FROM sessions WHERE id=?1", [f.id])
        .unwrap();
    assert!(f.evaluated().await.is_empty());
    assert_eq!(observed().await, Ok(0));
    let held = test_worker::pause(&f.store);
    assert!(observed().await.is_err());
    drop(held);
}
