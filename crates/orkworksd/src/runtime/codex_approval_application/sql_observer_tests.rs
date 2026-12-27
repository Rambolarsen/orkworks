use super::sql_tests::{fixture_with_root, ID};
use super::*;
use crate::session_store::StoreError;
use std::sync::atomic::{AtomicBool, Ordering};
fn result(
) -> Result<super::super::codex_native::NativeObservation, super::super::codex_native::NativeError>
{
    Ok(super::super::codex_native::NativeObservation {
        status: super::super::codex_approval::NativeStatus::Active,
        complete_singleton_root: true,
        started_at: Instant::now(),
    })
}
#[tokio::test]
async fn sql_observer_pipeline_classifies_stale_response_before_sql_publication() {
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_classifies_stale_response_before_sql_publication"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    assert!(writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap()
        .is_none());
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let diagnostic = Arc::new(std::sync::Mutex::new(DiagnosticMetrics::default()));
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .runtime
        .native_approval
        .as_mut()
        .unwrap()
        .diagnostic = Some(diagnostic.clone());
    let response = result();
    store
        .mutate_internal(
            ID.into(),
            super::sql_tests::CREATED.into(),
            None,
            crate::metadata::internal_mutations::InternalMutation::UserTitle {
                title: Some("newer work".into()),
            },
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    assert!(writes
        .finish_native_observation_coordinated_for_test(snapshot, response)
        .await
        .unwrap());
    {
        let metrics = diagnostic.lock().unwrap();
        assert_eq!(metrics.sql_observation_fresh, Some(false));
        assert_eq!(metrics.sql_reducer_locked, Some(true));
        assert_eq!(metrics.sql_effects_issued, Some(0));
    }
    let row = store.get(ID.into()).await.unwrap().unwrap();
    assert_eq!(row["label"], "newer work");
    assert_eq!(row["metadataRevision"], "3");
    assert_eq!(row["attention"], "needs_you");
    assert_eq!(
        state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
        Some("needs_you")
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_classifies_expired_wait_before_rpc() {
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_classifies_expired_wait_before_rpc"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    assert!(writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap()
        .is_none());
    let diagnostic = Arc::new(std::sync::Mutex::new(DiagnosticMetrics::default()));
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .runtime
        .native_approval
        .as_mut()
        .unwrap()
        .diagnostic = Some(diagnostic.clone());
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        diagnostic.lock().unwrap().sql_begin_reducer_locked,
        Some(true)
    );
    assert!(writes
        .finish_native_observation_coordinated_for_test(snapshot, result())
        .await
        .unwrap());
    {
        let metrics = diagnostic.lock().unwrap();
        assert!(metrics.sql_observation_fresh.is_some());
        assert_eq!(metrics.sql_reducer_locked, Some(true));
        assert_eq!(metrics.sql_effects_issued, Some(0));
    }
    let row = store.get(ID.into()).await.unwrap().unwrap();
    assert_eq!(row["metadataRevision"], "2");
    assert_eq!(row["attention"], "needs_you");
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_reads_sql_and_commits_only_current_rpc_effects() {
    // Exact commit/publication assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_reads_sql_and_commits_only_current_rpc_effects"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    // Tick publishes the due wait first; a fresh loop captures the subsequent RPC.
    assert!(writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["attention"],
        "needs_you"
    );
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.root(), "root");
    let diagnostic = Arc::new(std::sync::Mutex::new(DiagnosticMetrics::default()));
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .runtime
        .native_approval
        .as_mut()
        .unwrap()
        .diagnostic = Some(diagnostic.clone());
    let finish = writes
        .finish_native_observation_coordinated_for_test(snapshot, result())
        .await;
    let row = store.get(ID.into()).await.unwrap().unwrap();
    let stages = {
        let metrics = diagnostic.lock().unwrap();
        (
            metrics.sql_observation_fresh,
            metrics.sql_effects_issued,
            metrics.observation_age_ms,
            metrics.sql_reducer_locked,
        )
    };
    match (finish, stages.0, stages.1, stages.3) {
        (Ok(true), Some(true), Some(1), Some(false)) => {
            assert_eq!(row["attention"], "working", "observer stages: {stages:?}");
            assert_eq!(row["metadataRevision"], "3");
            assert_eq!(
                state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
                Some("working")
            );
        }
        (Ok(true), Some(false), Some(0), Some(true))
        | (Ok(true), Some(true), Some(0), Some(true))
        | (Err(StoreError::Expired), Some(true), Some(1), Some(false)) => {
            assert_eq!(row["attention"], "needs_you");
            assert_eq!(row["metadataRevision"], "2");
            assert_eq!(
                state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
                Some("needs_you")
            );
        }
        // On a slow computer the observer can lose its claim before or after the
        // commit. Either way the live session does not take the observation.
        (Ok(false), Some(true), Some(1), Some(false)) => {
            let saved = (&row["metadataRevision"], &row["attention"]);
            assert!(
                saved == (&"2".into(), &"needs_you".into())
                    || saved == (&"3".into(), &"working".into()),
                "{saved:?}"
            );
            assert_eq!(
                state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
                Some("needs_you")
            );
        }
        other => panic!("unexpected observer outcome {other:?}; stages: {stages:?}"),
    }
    store.close().await.unwrap();
}
#[tokio::test]
async fn sql_observer_pipeline_discards_a_hook_obsolete_rpc_result() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_discards_a_hook_obsolete_rpc_result"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let t = sessions
            .get_mut(ID)
            .unwrap()
            .runtime
            .native_approval
            .as_mut()
            .unwrap();
        t.hook_revision = t.hook_revision.map(|r| r + 1);
    }
    assert!(matches!(
        writes
            .finish_native_observation_coordinated_for_test(snapshot, result())
            .await,
        Err(StoreError::Conflict)
    ));
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["attention"],
        "needs_you"
    );
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "2"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_discards_all_obsolete_rpc_contexts_before_reduction() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_discards_all_obsolete_rpc_contexts_before_reduction"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    for change in [
        "input",
        "sequence",
        "hook",
        "tracker",
        "runtime",
        "control",
        "creation",
        "attention",
        "root",
        "harness",
        "ending",
        "inactive",
        "cancel",
        "workspace",
    ] {
        let (dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
        let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
        let cancelled = Arc::new(AtomicBool::new(false));
        writes
            .begin_native_observation(ID.into(), generation, cancelled.clone())
            .await
            .unwrap();
        let snapshot = writes
            .begin_native_observation(ID.into(), generation, cancelled.clone())
            .await
            .unwrap()
            .unwrap();
        let diagnostic = Arc::new(std::sync::Mutex::new(DiagnosticMetrics::default()));
        {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut(ID).unwrap();
            h.runtime.native_approval.as_mut().unwrap().diagnostic = Some(diagnostic.clone());
            match change {
                "input" => h.runtime.input_generation += 1,
                "sequence" => h.runtime.committed_input_sequence += 1,
                "hook" => {
                    let t = h.runtime.native_approval.as_mut().unwrap();
                    t.hook_revision = t.hook_revision.map(|r| r + 1);
                }
                "tracker" => {
                    let mut t = NativeApprovalState::new(generation);
                    t.root = Some("root".into());
                    t.diagnostic = Some(diagnostic.clone());
                    h.runtime.native_approval = Some(t);
                }
                "runtime" => {
                    h.runtime = super::super::session_runtime::SessionRuntime::detached(24, 80)
                }
                "control" => h.runtime.control_tx = tokio::sync::mpsc::channel(1).0,
                "creation" => h.info.created_at = "new creation".into(),
                "attention" => {
                    h.runtime.attention_owner.accepted_write();
                }
                "root" => h.info.resume.as_mut().unwrap().harness_session_id = Some("other".into()),
                "harness" => h.info.harness = Some("claude-code".into()),
                "ending" => h.info.lifecycle_phase = "ending".into(),
                "inactive" => h.active_work_hook = false,
                "cancel" => cancelled.store(true, Ordering::Release),
                "workspace" => {}
                _ => unreachable!(),
            }
        }
        if change == "workspace" {
            crate::test_support::replace_sql_workspace_context(&state, dir.path());
        }
        assert!(
            matches!(
                writes
                    .finish_native_observation_coordinated_for_test(snapshot, result())
                    .await,
                Err(StoreError::Conflict)
            ),
            "{change}"
        );
        assert_eq!(
            diagnostic.lock().unwrap().observations,
            0,
            "{change}: obsolete RPC must not enter the reducer"
        );
        assert_eq!(
            store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
            "2",
            "{change}"
        );
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn sql_observer_pipeline_snapshot_cannot_move_to_a_rebound_application_owner() {
    // Exact owner checks require an uncontended transition, as in the other SQL cases.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_snapshot_cannot_move_to_a_rebound_application_owner"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let other =
        crate::session_application::sql_writes::SessionWrites::bind(state, store.clone()).unwrap();
    assert!(matches!(
        other
            .finish_native_observation_coordinated_for_test(snapshot, result())
            .await,
        Err(StoreError::Conflict)
    ));
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "2"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_read_stall_cannot_adopt_a_replacement_tracker() {
    // The read-stall barrier requires an uncontended initial capture to reach SQL.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_read_stall_cannot_adopt_a_replacement_tracker"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let paused = crate::session_store::test_worker::pause(&store);
    let reader = tokio::spawn(async move {
        writes
            .begin_native_observation(ID.into(), generation, Arc::new(AtomicBool::new(false)))
            .await
    });
    crate::session_store::test_worker::wait_for_get(&store, ID).await;
    assert!(state.projection_lock.try_lock().is_ok());
    assert!(state.workspace.try_lock().is_ok());
    {
        let mut sessions = state
            .sessions
            .try_lock()
            .expect("SQL read retained the session guard");
        let h = sessions.get_mut(ID).unwrap();
        let mut t = NativeApprovalState::new(generation);
        t.root = Some("root".into());
        h.runtime.native_approval = Some(t);
    }
    drop(paused);
    assert!(matches!(reader.await.unwrap(), Err(StoreError::Conflict)));
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "1"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_metadata_read_time_cannot_refresh_an_old_rpc() {
    // Stale-RPC assertions require an uncontended post-read callback.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_metadata_read_time_cannot_refresh_an_old_rpc"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let response = result();
    let paused = crate::session_store::test_worker::pause(&store);
    let finisher = tokio::spawn(async move {
        writes
            .finish_native_observation_coordinated_for_test(snapshot, response)
            .await
    });
    crate::session_store::test_worker::wait_for_get(&store, ID).await;
    assert!(state.projection_lock.try_lock().is_ok());
    assert!(state.workspace.try_lock().is_ok());
    assert!(state.sessions.try_lock().is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(310)).await;
    drop(paused);
    assert!(finisher.await.unwrap().unwrap());
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "2"
    );
    let sessions = state.sessions.lock().unwrap();
    let h = &sessions[ID];
    assert_eq!(h.info.attention.as_deref(), Some("needs_you"));
    assert!(h
        .runtime
        .native_approval
        .as_ref()
        .unwrap()
        .protects_permission_wait(&h.runtime.attention_owner, &h.info));
    drop(sessions);
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_cancelled_metadata_read_never_publishes_a_tick() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_cancelled_metadata_read_never_publishes_a_tick"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let paused = crate::session_store::test_worker::pause(&store);
    let reader = tokio::spawn(async move {
        writes
            .begin_native_observation(ID.into(), generation, Arc::new(AtomicBool::new(false)))
            .await
    });
    crate::session_store::test_worker::wait_for_get(&store, ID).await;
    reader.abort();
    assert!(matches!(reader.await, Err(error) if error.is_cancelled()));
    drop(paused);
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "1"
    );
    assert_ne!(
        state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
        Some("needs_you")
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_discards_rpc_when_durable_native_identity_changes() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_discards_rpc_when_durable_native_identity_changes"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let response = result();
    store
        .mutate_internal(
            ID.into(),
            super::sql_tests::CREATED.into(),
            None,
            crate::metadata::internal_mutations::InternalMutation::HarnessReport {
                report: crate::metadata::HarnessSessionReport {
                    harness_session_id: "other-root".into(),
                    source: "codex_hook".into(),
                    confidence: 1.0,
                },
                timestamp: super::sql_tests::CREATED.into(),
                allow_codex_identity_replacement: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["resume"]["harnessSessionId"],
        "other-root"
    );
    assert!(matches!(
        writes
            .finish_native_observation_coordinated_for_test(snapshot, response)
            .await,
        Err(StoreError::Conflict)
    ));
    let row = store.get(ID.into()).await.unwrap().unwrap();
    assert_eq!(row["metadataRevision"], "3");
    assert_eq!(row["attention"], "needs_you");
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_preserves_new_work_recorded_during_rpc() {
    // Exact revision assertions require uncontended SQL commit/live publication.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_preserves_new_work_recorded_during_rpc"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let response = result();
    store
        .mutate_internal(
            ID.into(),
            super::sql_tests::CREATED.into(),
            None,
            crate::metadata::internal_mutations::InternalMutation::UserTitle {
                title: Some("newer work".into()),
            },
        )
        .await
        .unwrap();
    let diagnostic = Arc::new(std::sync::Mutex::new(DiagnosticMetrics::default()));
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(ID)
        .unwrap()
        .runtime
        .native_approval
        .as_mut()
        .unwrap()
        .diagnostic = Some(diagnostic.clone());
    let finish = writes
        .finish_native_observation_coordinated_for_test(snapshot, response)
        .await;
    let row = store.get(ID.into()).await.unwrap().unwrap();
    let stages = {
        let metrics = diagnostic.lock().unwrap();
        (
            metrics.sql_observation_fresh,
            metrics.sql_effects_issued,
            metrics.observation_age_ms,
            metrics.sql_reducer_locked,
        )
    };
    assert_eq!(row["label"], "newer work");
    match (finish, stages.0, stages.1, stages.3) {
        (Ok(true), Some(true), Some(1), Some(false)) => {
            assert_eq!(row["metadataRevision"], "4", "observer stages: {stages:?}");
            assert_eq!(row["attention"], "working");
        }
        (Ok(true), Some(false), Some(0), Some(true))
        | (Ok(true), Some(true), Some(0), Some(true))
        | (Err(StoreError::Expired), Some(true), Some(1), Some(false)) => {
            assert_eq!(row["metadataRevision"], "3");
            assert_eq!(row["attention"], "needs_you");
        }
        // On a slow computer the observer can lose its claim before or after
        // the commit. Either way the revision and the attention go together.
        (Ok(false), Some(true), Some(1), Some(false)) => {
            let saved = (&row["metadataRevision"], &row["attention"]);
            assert!(
                saved == (&"3".into(), &"needs_you".into())
                    || saved == (&"4".into(), &"working".into()),
                "{saved:?}"
            );
        }
        other => panic!("unexpected observer outcome {other:?}; stages: {stages:?}"),
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_rejects_a_response_requested_before_its_snapshot() {
    // This freshness check requires an uncontended transition during setup.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_rejects_a_response_requested_before_its_snapshot"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let old_response = result();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        writes
            .finish_native_observation_coordinated_for_test(snapshot, old_response)
            .await,
        Err(StoreError::Conflict)
    ));
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "2"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_pipeline_retains_post_rpc_metadata_read_deadline_errors() {
    // Exact deadline checks require an uncontended transition, as in the other SQL cases.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_pipeline_retains_post_rpc_metadata_read_deadline_errors"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .unwrap();
    let response = result();
    let paused = crate::session_store::test_worker::pause(&store);
    let finish = tokio::spawn(async move {
        writes
            .finish_native_observation_coordinated_for_test(snapshot, response)
            .await
    });
    crate::session_store::test_worker::wait_for_get(&store, ID).await;
    let deadline = tokio::time::timeout(std::time::Duration::from_secs(4), finish).await;
    drop(paused);
    assert!(matches!(
        deadline.unwrap().unwrap(),
        Err(StoreError::Expired)
    ));
    assert_eq!(
        store.get(ID.into()).await.unwrap().unwrap()["metadataRevision"],
        "2"
    );
    assert_eq!(
        state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
        Some("needs_you")
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_recovers_rpc_polling_after_detached_wait_without_adopting_proof() {
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_recovers_rpc_polling_after_detached_wait_without_adopting_proof"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut held = crate::session_store::test_worker::hold_next_internal(&store, ID);
    let writer = writes.clone();
    let cancellation = cancelled.clone();
    let pending = tokio::spawn(async move {
        writer
            .begin_native_observation(ID.into(), generation, cancellation)
            .await
    });
    held.entered().await;
    let transition = state.prompt_transition_lock.lock().unwrap();
    drop(held);
    assert!(pending.await.unwrap().unwrap().is_some());
    drop(transition);
    assert_ne!(
        state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
        Some("needs_you")
    );
    let mut snapshot = None;
    for _ in 0..2 {
        snapshot = writes
            .begin_native_observation(ID.into(), generation, cancelled.clone())
            .await
            .unwrap();
        if snapshot.is_some() {
            break;
        }
    }
    let snapshot = snapshot.expect("polling must resume after transition contention clears");
    // A stale native baseline can conservatively reissue ShowWait. SQL already
    // holds that wait, so no-op is safe and must not adopt the skipped proof.
    let _applied = writes
        .finish_native_observation_coordinated_for_test(snapshot, result())
        .await
        .unwrap();
    assert!(
        writes
            .begin_native_observation(ID.into(), generation, Arc::new(AtomicBool::new(false)))
            .await
            .unwrap()
            .is_some(),
        "a protected no-op must not stop subsequent RPC polling"
    );
    let record = store.get(ID.into()).await.unwrap().unwrap();
    assert_eq!(record["attention"], "needs_you");
    assert_eq!(record["metadataRevision"], "2");
    assert!(state.sessions.lock().unwrap()[ID]
        .runtime
        .native_approval
        .as_ref()
        .unwrap()
        .sql_ownership
        .is_none());
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_conflicting_tick_preserves_existing_wait_and_resumes_rpc() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_conflicting_tick_preserves_existing_wait_and_resumes_rpc"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
    let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
    let cancelled = Arc::new(AtomicBool::new(false));
    writes
        .begin_native_observation(ID.into(), generation, cancelled.clone())
        .await
        .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let h = sessions.get_mut(ID).unwrap();
        let tracker = h.runtime.native_approval.as_mut().unwrap();
        tracker.reducer.invalidate(tracker.fence);
        let start = Instant::now() - std::time::Duration::from_secs(2);
        tracker.observe_sql(
            &h.runtime.attention_owner,
            super::super::codex_approval::NativeStatus::Active,
            true,
            start,
            start,
        );
        tracker.hook_sql(
            &h.runtime.attention_owner,
            HookEvent::PreToolUse,
            Some("next-tool"),
            start,
        );
        tracker.hook_sql(
            &h.runtime.attention_owner,
            HookEvent::PermissionRequest,
            None,
            start,
        );
        let now = Instant::now();
        assert_eq!(
            tracker
                .observe_sql(
                    &h.runtime.attention_owner,
                    super::super::codex_approval::NativeStatus::ApprovalPending,
                    true,
                    now,
                    now
                )
                .len(),
            1
        );
    }
    let snapshot = writes
        .begin_native_observation(ID.into(), generation, cancelled)
        .await
        .unwrap()
        .expect("a rejected tick must not starve subsequent RPCs");
    assert!(writes
        .finish_native_observation_coordinated_for_test(snapshot, result())
        .await
        .unwrap());
    let record = store.get(ID.into()).await.unwrap().unwrap();
    assert_eq!(record["attention"], "needs_you");
    assert_eq!(record["metadataRevision"], "2");
    let sessions = state.sessions.lock().unwrap();
    let h = &sessions[ID];
    assert_eq!(h.info.attention.as_deref(), Some("needs_you"));
    assert!(h
        .runtime
        .native_approval
        .as_ref()
        .unwrap()
        .sql_ownership
        .is_some());
    drop(sessions);
    store.close().await.unwrap();
}

#[tokio::test]
async fn sql_observer_effect_read_cannot_adopt_a_replacement_controller() {
    // Snapshot setup and ownership assertions require an uncontended transition.
    let module = module_path!().split_once("::").unwrap().1;
    if super::sql_tests::isolated_test(format!(
        "{module}::sql_observer_effect_read_cannot_adopt_a_replacement_controller"
    ))
    .await
    {
        return;
    }
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    for clear in [false, true] {
        let (_dir, state, store, writes, _effect, _commands) = fixture_with_root("root").await;
        let generation = state.sessions.lock().unwrap()[ID].runtime.run_generation();
        let cancelled = Arc::new(AtomicBool::new(false));
        let snapshot = if clear {
            writes
                .begin_native_observation(ID.into(), generation, cancelled.clone())
                .await
                .unwrap();
            Some(
                writes
                    .begin_native_observation(ID.into(), generation, cancelled.clone())
                    .await
                    .unwrap()
                    .unwrap(),
            )
        } else {
            None
        };
        let mut held = crate::session_store::test_worker::hold_nth_get(&store, ID, 2);
        let owner = writes.clone();
        let pending = tokio::spawn(async move {
            if let Some(snapshot) = snapshot {
                owner
                    .finish_native_observation_coordinated_for_test(snapshot, result())
                    .await
                    .map(|_| None)
            } else {
                owner
                    .begin_native_observation(ID.into(), generation, cancelled)
                    .await
            }
        });
        held.entered().await;
        let (replacement, _replacement_commands) = tokio::sync::mpsc::channel(1);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(ID)
            .unwrap()
            .runtime
            .control_tx = replacement;
        drop(held);
        let outcome = pending.await.unwrap();
        if clear {
            assert!(matches!(outcome, Err(StoreError::Conflict)));
        } else {
            let snapshot = outcome
                .unwrap()
                .expect("obsolete tick must not publish under the replacement controller");
            assert!(matches!(
                writes
                    .finish_native_observation_coordinated_for_test(snapshot, result())
                    .await,
                Err(StoreError::Conflict)
            ));
        }
        let record = store.get(ID.into()).await.unwrap().unwrap();
        assert_eq!(record["metadataRevision"], if clear { "2" } else { "1" });
        assert_eq!(
            state.sessions.lock().unwrap()[ID].info.attention.as_deref(),
            if clear { Some("needs_you") } else { None }
        );
        store.close().await.unwrap();
    }
}
