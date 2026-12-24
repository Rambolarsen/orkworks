use super::SessionApplication;
use crate::metadata::TerminalOutputRecord;
use crate::test_support::{test_app_state_with_workspace, test_session_metadata};
use crate::workflow_observations::{
    Impact, ObservationCandidate, ObservationKind, ObservationOrigin,
};
use std::fs;

#[derive(Debug, PartialEq)]
struct Evidence {
    session: bool,
    replay: bool,
    observations: usize,
    proposals: usize,
}

fn inspect(app: &SessionApplication) -> Evidence {
    app.refresh_workflow_recommendations();
    let guard = app.state.workspace.lock().unwrap();
    let ws = guard.as_ref().unwrap();
    assert!(ws.metadata.read_session("keeper").is_some());
    assert_eq!(
        ws.metadata.read_terminal_output("keeper", 10),
        vec![TerminalOutputRecord::raw("keeper", "")]
    );
    Evidence {
        session: ws.metadata.read_session("target").is_some(),
        replay: !ws.metadata.read_terminal_output("target", 10).is_empty(),
        observations: ws
            .workflow_observations
            .workspace_observations()
            .unwrap()
            .len(),
        proposals: ws.recommendation_store.list().unwrap().len(),
    }
}

#[derive(Clone, Copy, Debug)]
enum Rollback {
    Proposal,
    Observations,
    Replay,
    All,
}

#[derive(Clone, Copy, Debug)]
enum Removal {
    Forget,
    Expiry,
}

const CREATED: &str = "2024-01-01T00:00:00Z";

async fn expire(app: &SessionApplication) {
    use crate::runtime::retention::retention_cleanup_once;
    use chrono::{DateTime, Duration, Utc};

    let state = &app.state;
    // Simulate settings delivery without replacing the defaults under test.
    state.retention_config.write().await.applied = true;
    let archived = CREATED.parse::<DateTime<Utc>>().unwrap() + Duration::days(7);
    retention_cleanup_once(state, archived).await;
    {
        let guard = state.workspace.lock().unwrap();
        let org = &guard.as_ref().unwrap().metadata.organization;
        for id in ["target", "keeper"] {
            let details = org.read_details(id, CREATED, true, false).unwrap();
            assert_eq!(
                details.state,
                crate::session_archive::SessionState::Archived
            );
            assert_eq!(details.archived_at, Some(archived.to_rfc3339()));
        }
        org.set_favorited_at("keeper", CREATED, true, &archived.to_rfc3339())
            .unwrap();
    }
    let expiry = archived + Duration::days(30);
    retention_cleanup_once(state, expiry - Duration::seconds(1)).await;
    assert_eq!(inspect(app), PRESENT);
    retention_cleanup_once(state, expiry).await;
}

const PRESENT: Evidence = Evidence {
    session: true,
    replay: true,
    observations: 2,
    proposals: 1,
};

// Open synchronously so delayed evaluations cannot retain a workspace lease
// across simulated restarts. Drive the evaluator explicitly in inspect().
fn exercise(removal: Removal, rollback: Rollback) -> Evidence {
    let home = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let open = || {
        let state = test_app_state_with_workspace(root.path());
        *state.workspace.lock().unwrap() = None;
        let app = SessionApplication::new(state);
        app.open_workspace(root.path().to_path_buf(), home.path())
            .unwrap();
        app
    };
    let app = open();
    let dir = {
        let guard = app.state.workspace.lock().unwrap();
        let ws = guard.as_ref().unwrap();
        for id in ["target", "keeper"] {
            ws.metadata.write_session(&test_session_metadata(
                id,
                id,
                root.path().display().to_string(),
                "ended",
                CREATED,
                CREATED,
            ));
            ws.metadata
                .append_terminal_output_records(id, &[TerminalOutputRecord::raw(id, "")]);
        }
        for key in ["first", "second"] {
            ws.workflow_observations
                .record_observation(
                    "target",
                    ObservationOrigin::Peon,
                    key,
                    ObservationCandidate {
                        kind: ObservationKind::Obstacle,
                        description: "The setup blocks progress".into(),
                        evidence: format!("{key} failure"),
                        problem_area: None,
                        reported_impact: Impact::Medium,
                        confidence: Some(0.8),
                    },
                )
                .unwrap();
        }
        ws.metadata.root_path().to_path_buf()
    };
    assert_eq!(inspect(&app), PRESENT);
    let proposal = fs::read_dir(dir.join("recommendations"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    let observations = dir.join("workflow-observations/target.ndjson");
    let session = dir.join("sessions/target.json");
    let replay = dir.join("events/target.terminal");
    let evidence = [&proposal, &observations, &session, &replay];
    let paths = match rollback {
        Rollback::Proposal => vec![&proposal],
        Rollback::Observations => vec![&observations],
        Rollback::Replay => vec![&replay],
        Rollback::All => evidence.to_vec(),
    };
    let copies: Vec<_> = paths.iter().map(|path| fs::read(path).unwrap()).collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    match removal {
        Removal::Forget => {
            runtime.block_on(app.forget_session("target")).unwrap();
        }
        Removal::Expiry => runtime.block_on(expire(&app)),
    }
    drop(runtime);
    drop(app);
    for path in evidence {
        assert!(
            !path.try_exists().unwrap(),
            "{removal:?} left {}",
            path.display()
        );
    }
    assert_eq!(inspect(&open()), ABSENT);
    for (path, bytes) in paths.iter().zip(copies) {
        fs::write(path, bytes).unwrap();
    }
    inspect(&open())
}

const ABSENT: Evidence = Evidence {
    session: false,
    replay: false,
    observations: 0,
    proposals: 0,
};

#[test]
fn reopen_scrubs_a_restored_proposal_referencing_a_forgotten_session() {
    assert_eq!(exercise(Removal::Forget, Rollback::Proposal), ABSENT);
}

#[test]
fn default_expiry_removes_evidence_and_scrubs_a_restored_proposal() {
    assert_eq!(exercise(Removal::Expiry, Rollback::Proposal), ABSENT);
}

#[test]
#[ignore = "manual external rollback drill, inspect reported evidence before qualifying recovery"]
fn report_external_rollback_exposure() {
    for removal in [Removal::Forget, Removal::Expiry] {
        for rollback in [Rollback::Observations, Rollback::Replay, Rollback::All] {
            eprintln!(
                "{removal:?} {rollback:?}: {:?}",
                exercise(removal, rollback)
            );
        }
    }
}
