//! Real-caller Stage 2 enrollment, fault-injection, and multi-threaded
//! lock-order stress tests across all six audited `orkworksd` mutation surfaces.

#[cfg(unix)]
use std::collections::BTreeSet;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex, RwLock as StdRwLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;

use super::{
    CaptureUnavailable, ConfigurationCaptureOwner, MutationKind, QualifiedRecoveryProof,
    StartupEnvironmentIdentity, UncertaintyReason,
};
#[cfg(unix)]
use crate::harness::integration::{IntegrationKey, IntegrationRegistration};
use crate::harness::store::{AtomicWriter, HarnessStore, HarnessStoreError};
#[cfg(unix)]
use crate::harness_integration_application::{
    HarnessIntegrationApplication, IntegrationApplicationError, IntegrationInspection,
    IntegrationMutation, IntegrationMutationRequest, IntegrationRevisionExpectation,
    IntegrationTarget,
};
use crate::http::harness_handlers::{
    create_harness, delete_harness, duplicate_harness, list_harnesses, remove_harness_profile,
    update_harness,
};
use crate::metadata::{self, HarnessSessionReport, WorkspaceMemory};
use crate::runtime::retention::retention_cleanup_once;
use crate::runtime::session_runtime::SessionRuntime;
use crate::session_application::sql_writes::{
    NativeIdentityReport, SessionWrites, SqlIdentityOutcome,
};
use crate::session_application::SessionApplication;
use crate::session_store::SessionStore;
use crate::test_support::test_app_state_with_workspace;
#[cfg(unix)]
use crate::test_support::FakeHome;
use crate::workspace_runtime::WorkspaceLease;
use crate::{AppState, PeonState, RetentionConfig, SessionHandle, WorkspaceState};

fn complete_proof() -> QualifiedRecoveryProof {
    QualifiedRecoveryProof {
        catalog_verified: true,
        workspace_verified: true,
        hook_observation_verified: true,
        probe_cache_verified: true,
    }
}

async fn json_body(response: axum::response::Response) -> serde_json::Value {
    serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap()
}

fn custom_definition(id: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "launch": {
            "kind": "command-template",
            "command": id,
            "args": [],
            "modelPrefix": null
        }
    })
}

fn state_with_custom_harness_store(
    workspace_path: &Path,
    harness_store: Arc<HarnessStore>,
    startup_error: bool,
) -> Arc<AppState> {
    let metadata_root = workspace_path.join(".orkworks-test");
    let (loaded, loaded_startup_error) = harness_store.load_for_startup();
    let harness_catalog = Arc::new(StdRwLock::new(loaded.registry));
    let capture_owner = ConfigurationCaptureOwner::new_startup(
        StartupEnvironmentIdentity::current(),
        startup_error || loaded_startup_error.is_some(),
    );
    Arc::new(AppState {
        sessions: Mutex::new(HashMap::new()),
        projection_lock: Mutex::new(()),
        prompt_transition_lock: Mutex::new(()),
        updates: Default::default(),
        session_directory_state: Default::default(),
        git_context_cache: Default::default(),
        session_pids: Mutex::new(HashMap::new()),
        workspace: Mutex::new(Some(WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: workspace_path.to_path_buf(),
            metadata: metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        })),
        peon: PeonState {
            last_output: StdRwLock::new(HashMap::new()),
            last_inference: StdRwLock::new(HashMap::new()),
            in_flight: StdRwLock::new(HashSet::new()),
            label_hint: StdRwLock::new(HashMap::new()),
            label_pending: StdRwLock::new(HashSet::new()),
            label_epochs: StdRwLock::new(HashMap::new()),
            input_buf: StdRwLock::new(HashMap::new()),
            reported_cwd: StdRwLock::new(HashMap::new()),
            diagnostics: StdRwLock::new(HashMap::new()),
            config: crate::peon::PeonConfig::from_env(),
        },
        harness_catalog: harness_catalog.clone(),
        harness_store,
        integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
        capture_owner,
        retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
        bound_port: AtomicU16::new(0),
        providers: crate::providers::ProviderManager::new_with_catalog(harness_catalog),
    })
}

struct PausingFailingWriter {
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
    fail_with_io: Arc<AtomicBool>,
}

impl AtomicWriter for PausingFailingWriter {
    fn replace_if_revision(
        &self,
        target: &Path,
        _expected_revision: Option<[u8; 32]>,
        contents: &[u8],
    ) -> Result<(), HarnessStoreError> {
        self.entered.wait();
        self.release.wait();
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Simulate a partial/post-disk-write I/O failure.
        std::fs::write(target, contents)?;
        if self.fail_with_io.load(Ordering::SeqCst) {
            return Err(HarnessStoreError::Io(std::io::Error::other(
                "injected post-write sync failure",
            )));
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn surface1_harness_handlers_enroll_pre_write_vs_post_write_io_failure_and_startup_error() {
    let dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(dir.path());
    let env = state.capture_owner.startup_env().clone();

    // Read-only handlers must NOT advance the capture epoch.
    let before = state.capture_owner.snapshot_if_available().unwrap();
    let listed = json_body(list_harnesses(State(state.clone())).await.into_response()).await;
    let preview = duplicate_harness(State(state.clone()), AxumPath("copilot".into()))
        .await
        .into_response();
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = json_body(preview).await;
    assert_eq!(state.capture_owner.current_epoch(), before.epoch);
    assert_eq!(
        state.capture_owner.verify_publication(&before, &env),
        Ok(())
    );

    // create_harness advances epoch cleanly and invalidates `before`.
    let created = create_harness(
        State(state.clone()),
        Bytes::from(
            serde_json::json!({
                "definition": preview["definition"].clone(),
                "duplicateSourceId": "copilot",
                "expectedRevision": listed["documentRevision"],
            })
            .to_string(),
        ),
    )
    .await
    .into_response();
    assert_eq!(created.status(), StatusCode::CREATED);
    let created_body = json_body(created).await;
    assert_eq!(
        state.capture_owner.verify_publication(&before, &env),
        Err(CaptureUnavailable::EpochChanged)
    );
    let after_create = state.capture_owner.snapshot_if_available().unwrap();
    assert!(after_create.epoch > before.epoch);
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Pre-write rejection (stale revision) calls abort_before_effect: advances epoch, NOT uncertain.
    let stale_update = update_harness(
        State(state.clone()),
        AxumPath("copilot-local".into()),
        Bytes::from(
            serde_json::json!({
                "kind": "CustomReplace",
                "definition": custom_definition("copilot-local", "Stale"),
                "expectedRevision": listed["documentRevision"],
            })
            .to_string(),
        ),
    )
    .await
    .into_response();
    assert_eq!(stale_update.status(), StatusCode::CONFLICT);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);
    let after_stale = state.capture_owner.snapshot_if_available().unwrap();
    assert!(after_stale.epoch > after_create.epoch);

    // Clean update_harness advances epoch.
    let updated = update_harness(
        State(state.clone()),
        AxumPath("copilot-local".into()),
        Bytes::from(
            serde_json::json!({
                "kind": "CustomReplace",
                "definition": custom_definition("copilot-local", "Updated"),
                "expectedRevision": created_body["documentRevision"],
            })
            .to_string(),
        ),
    )
    .await
    .into_response();
    assert_eq!(updated.status(), StatusCode::OK);
    let updated_body = json_body(updated).await;
    let after_update = state.capture_owner.snapshot_if_available().unwrap();
    assert!(after_update.epoch > after_stale.epoch);

    // remove_harness_profile advances epoch cleanly.
    let removed_profile = remove_harness_profile(
        State(state.clone()),
        AxumPath("copilot-local".into()),
        Bytes::from(
            serde_json::json!({
                "expectedRevision": updated_body["documentRevision"],
            })
            .to_string(),
        ),
    )
    .await
    .into_response();
    assert_eq!(removed_profile.status(), StatusCode::OK);
    let removed_body = json_body(removed_profile).await;
    let after_profile = state.capture_owner.snapshot_if_available().unwrap();
    assert!(after_profile.epoch > after_update.epoch);

    // delete_harness advances epoch cleanly.
    let deleted = delete_harness(
        State(state.clone()),
        AxumPath("copilot-local".into()),
        Bytes::from(
            serde_json::json!({
                "expectedRevision": removed_body["documentRevision"],
            })
            .to_string(),
        ),
    )
    .await
    .into_response();
    assert_eq!(deleted.status(), StatusCode::OK);
    let after_delete = state.capture_owner.snapshot_if_available().unwrap();
    assert!(after_delete.epoch > after_profile.epoch);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Injected AtomicWriter pausing inside spawn_blocking proves WriterInFlight,
    // and post-write Io failure latches Uncertain(HarnessStoreWriteFailure).
    let fault_dir = tempfile::tempdir().unwrap();
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let fail_with_io = Arc::new(AtomicBool::new(true));
    let writer = Arc::new(PausingFailingWriter {
        entered: entered.clone(),
        release: release.clone(),
        fail_with_io: fail_with_io.clone(),
    });
    let builtins = Arc::new(
        crate::harness::definition::BuiltinDocument::parse(
            crate::harness::definition::EMBEDDED_BUILTINS,
        )
        .unwrap(),
    );
    let store = Arc::new(HarnessStore::with_writer(
        fault_dir.path().join("harnesses.json"),
        builtins.clone(),
        writer,
    ));
    let fault_state = state_with_custom_harness_store(fault_dir.path(), store, false);
    let task_state = fault_state.clone();
    let create_task = tokio::spawn(async move {
        create_harness(
            State(task_state),
            Bytes::from(
                serde_json::json!({
                    "definition": custom_definition("fault-local", "Fault Local"),
                    "expectedRevision": null,
                })
                .to_string(),
            ),
        )
        .await
        .into_response()
    });
    entered.wait();
    assert_eq!(fault_state.capture_owner.in_flight_writers(), 1);
    assert_eq!(
        fault_state.capture_owner.snapshot_if_available(),
        Err(CaptureUnavailable::WriterInFlight)
    );
    release.wait();
    let fault_response = create_task.await.unwrap();
    assert_eq!(fault_response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(fault_state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        fault_state.capture_owner.snapshot_if_available(),
        Err(CaptureUnavailable::Uncertain(
            UncertaintyReason::HarnessStoreWriteFailure
        ))
    );

    // Manual writers are NEVER blocked while Uncertain is latched; and a clean write does NOT clear Uncertain.
    fail_with_io.store(false, Ordering::SeqCst);
    let current_rev = fault_state
        .harness_store
        .snapshot()
        .unwrap()
        .document_revision;
    let task_state2 = fault_state.clone();
    let second_task = tokio::spawn(async move {
        create_harness(
            State(task_state2),
            Bytes::from(
                serde_json::json!({
                    "definition": custom_definition("second-local", "Second Local"),
                    "expectedRevision": current_rev,
                })
                .to_string(),
            ),
        )
        .await
        .into_response()
    });
    entered.wait();
    release.wait();
    assert_eq!(second_task.await.unwrap().status(), StatusCode::CREATED);
    assert_eq!(
        fault_state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::HarnessStoreWriteFailure)
    );
    assert!(fault_state
        .capture_owner
        .recover_qualified(complete_proof())
        .is_ok());

    // Startup invalid harnesses.json initializes capture_owner as Uncertain(StartupInvalidHarnessDocument).
    let invalid_dir = tempfile::tempdir().unwrap();
    let invalid_path = invalid_dir.path().join("harnesses.json");
    std::fs::write(&invalid_path, "{ not valid json").unwrap();
    let invalid_store = Arc::new(HarnessStore::new(invalid_path, builtins));
    let invalid_state = state_with_custom_harness_store(invalid_dir.path(), invalid_store, false);
    assert_eq!(
        invalid_state.capture_owner.snapshot_if_available(),
        Err(CaptureUnavailable::Uncertain(
            UncertaintyReason::StartupInvalidHarnessDocument
        ))
    );
}

#[tokio::test]
async fn surface2_active_selection_aba_set_active_session_and_revocation_failure() {
    let ws_dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(ws_dir.path());
    let app = SessionApplication::new(state.clone());
    let env = state.capture_owner.startup_env().clone();

    // 1. set_active_harnesses_at: identical active IDs and observed A -> B -> A.
    let rev0 = app
        .set_active_harnesses_at(vec!["codex".into()], 0)
        .unwrap()
        .active_harness_revision;
    let snap_a1 = state.capture_owner.snapshot_if_available().unwrap();
    // Repeated identical selection still advances epoch.
    let rev1 = app
        .set_active_harnesses_at(vec!["codex".into()], rev0)
        .unwrap()
        .active_harness_revision;
    assert_eq!(state.capture_owner.current_epoch(), snap_a1.epoch + 1);
    assert_eq!(
        state.capture_owner.verify_publication(&snap_a1, &env),
        Err(CaptureUnavailable::EpochChanged)
    );
    // A -> B -> A invalidates prior A snapshot.
    let snap_before_aba = state.capture_owner.snapshot_if_available().unwrap();
    let rev2 = app
        .set_active_harnesses_at(vec!["claude-code".into()], rev1)
        .unwrap()
        .active_harness_revision;
    let rev3 = app
        .set_active_harnesses_at(vec!["codex".into()], rev2)
        .unwrap()
        .active_harness_revision;
    assert_eq!(
        state.capture_owner.current_epoch(),
        snap_before_aba.epoch + 2
    );
    assert_eq!(
        state
            .capture_owner
            .verify_publication(&snap_before_aba, &env),
        Err(CaptureUnavailable::EpochChanged)
    );
    // Stale revision pre-effect rejection calls abort_before_effect (not uncertain).
    assert!(app
        .set_active_harnesses_at(vec!["codex".into()], rev2)
        .is_err());
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // 2. set_active_session advances epoch cleanly.
    let before_session = state.capture_owner.snapshot_if_available().unwrap();
    app.set_active_session("sess-1").unwrap();
    assert_eq!(
        state.capture_owner.current_epoch(),
        before_session.epoch + 1
    );
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // 3. revocation_persistence_failed after disabling claude-code latches ActiveSelectionPartialFailure.
    let rev_with_claude = app
        .set_active_harnesses_at(vec!["claude-code".into()], rev3)
        .unwrap()
        .active_harness_revision;
    let revoke_sid = format!("stage2-revoke-{}", uuid::Uuid::new_v4());
    let sessions_dir = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .root_path()
        .join("sessions");
    std::fs::create_dir_all(
        sessions_dir
            .join(format!("{revoke_sid}.json"))
            .join("blocker"),
    )
    .unwrap();
    let mut info = crate::test_support::test_session_info(
        &revoke_sid,
        "Claude Revoke",
        ws_dir.path().display().to_string(),
        "running",
        "2026-01-01T00:00:00Z",
    );
    info.harness = Some("claude-code".into());
    info.harness_id = Some("claude-code".into());
    let (kill_tx, _) = tokio::sync::watch::channel(false);
    state.sessions.lock().unwrap().insert(
        revoke_sid.clone(),
        SessionHandle {
            info,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime: SessionRuntime::detached(24, 80),
            terminal_attached: false,
            resume_in_progress: false,
            capacity: Default::default(),
            active_work_hook: false,
        },
    );
    let authority = crate::runtime::prompt_authority::registry();
    authority.issue_with_native_id(&revoke_sid, "claude-code", "gen-1", Some("native-1"));
    assert!(authority.activate(&revoke_sid, "claude-code", "gen-1", "native-1"));

    let revoke_err = app.set_active_harnesses_at(vec![], rev_with_claude);
    assert!(revoke_err.is_err());
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::ActiveSelectionPartialFailure)
    );
}

#[tokio::test]
#[cfg(unix)]
async fn surface2_open_workspace_generation_reopen_and_partial_failure() {
    let home = tempfile::tempdir().unwrap();
    let _fake_home = FakeHome::set(home.path());
    let ws_dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(ws_dir.path());
    let app = SessionApplication::new(state.clone());
    let env = state.capture_owner.startup_env().clone();

    // open_workspace & same-path reopen advance BOTH epoch AND workspace_generation.
    let gen0 = state.capture_owner.workspace_generation();
    let epoch_before_open = state.capture_owner.current_epoch();
    app.open_workspace(ws_dir.path().to_path_buf()).unwrap();
    assert_eq!(state.capture_owner.workspace_generation(), gen0 + 1);
    assert!(state.capture_owner.current_epoch() > epoch_before_open);
    let snap_open1 = state.capture_owner.snapshot_if_available().unwrap();

    // Same-path reopen still bumps workspace_generation and invalidates snap_open1.
    app.open_workspace(ws_dir.path().to_path_buf()).unwrap();
    assert_eq!(state.capture_owner.workspace_generation(), gen0 + 2);
    assert_eq!(
        state.capture_owner.verify_publication(&snap_open1, &env),
        Err(CaptureUnavailable::EpochChanged)
    );
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Post-side-effect failure inside open_workspace latches Uncertain(WorkspaceAdoptionOrPartialFailure).
    let broken_ws = tempfile::tempdir().unwrap();
    let broken_canonical = std::fs::canonicalize(broken_ws.path()).unwrap();
    let broken_global = crate::workspace_runtime::orkworks_global_dir(&broken_canonical).unwrap();
    std::fs::create_dir_all(broken_global.join("workspace.json")).unwrap();
    let broken_err = app.open_workspace(broken_ws.path().to_path_buf());
    assert!(broken_err.is_err());
    assert_eq!(
        state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::WorkspaceAdoptionOrPartialFailure)
    );
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
}

#[tokio::test]
async fn surface2_forget_session_and_retention_stage2_enroll() {
    // 1. forget_session: pre-effect NotFound aborts cleanly; real delete advances epoch.
    let dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(dir.path());
    let app = SessionApplication::new(state.clone());

    let before_missing = state.capture_owner.current_epoch();
    assert!(app.forget_session("does-not-exist").await.is_err());
    assert!(state.capture_owner.current_epoch() > before_missing);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    let forget_id = "forget-stage2";
    {
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        store.write_session(&crate::test_support::test_session_metadata(
            forget_id,
            "Forget Stage2",
            dir.path().display().to_string(),
            "ended",
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
        ));
        store.write_workspace_memory(&WorkspaceMemory {
            last_active_session_id: Some(forget_id.into()),
            last_active_at: Some("2026-01-01T00:00:00Z".into()),
            active_harness_ids: vec![],
            active_harness_revision: 0,
        });
    }
    let before_forget = state.capture_owner.snapshot_if_available().unwrap();
    app.forget_session(forget_id).await.unwrap();
    assert_eq!(state.capture_owner.current_epoch(), before_forget.epoch + 1);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // 2. retention_cleanup_once Stage 2 deletes expired archived session and advances epoch.
    let ret_dir = tempfile::tempdir().unwrap();
    let ret_state = test_app_state_with_workspace(ret_dir.path());
    let archived_id = "archived-expired";
    {
        let ws = ret_state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        let mut meta = crate::test_support::test_session_metadata(
            archived_id,
            "Archived Expired",
            ret_dir.path().display().to_string(),
            "ended",
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
        );
        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        store.write_session(&meta);
        store
            .organization
            .write_at(
                archived_id,
                "2026-01-01T00:00:00Z",
                crate::session_archive::SessionState::Archived,
                "2026-01-02T00:00:00Z",
            )
            .unwrap();
        store.write_workspace_memory(&WorkspaceMemory {
            last_active_session_id: Some(archived_id.into()),
            last_active_at: Some("2026-01-02T00:00:00Z".into()),
            active_harness_ids: vec![],
            active_harness_revision: 0,
        });
    }
    {
        let mut cfg = ret_state.retention_config.write().await;
        cfg.applied = true;
        cfg.auto_archive_after_days = 0;
        cfg.delete_archived_after_days = 7;
    }
    let now = chrono::DateTime::parse_from_rfc3339("2026-02-01T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let before_retention = ret_state.capture_owner.snapshot_if_available().unwrap();
    retention_cleanup_once(&ret_state, now).await;
    assert_eq!(
        ret_state.capture_owner.current_epoch(),
        before_retention.epoch + 1
    );
    assert_eq!(ret_state.capture_owner.uncertainty_reason(), None);
    assert!(!ret_state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .session_file_exists(archived_id));
}

#[tokio::test]
#[cfg(unix)]
async fn surface2_sql_settings_cleanup_enrolls_and_fails_closed() {
    // CapturedDeletion::clear_settings (Stage::Settings) is Unix-only; test both
    // clean commit and injected WouldBlock failure -> UncertaintyReason::WorkspaceMemoryWriteFailure.
    let sql_dir = tempfile::tempdir().unwrap();
    let sql_state = test_app_state_with_workspace(sql_dir.path());
    let session_id = "sql-settings-clear";
    let created = "2026-01-01T00:00:00Z";
    let (root, path_str) = {
        let mut ws_guard = sql_state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        ws.metadata.write_workspace_memory(&WorkspaceMemory {
            last_active_session_id: Some(session_id.into()),
            last_active_at: Some(created.into()),
            active_harness_ids: vec![],
            active_harness_revision: 0,
        });
        (ws.metadata.root_path(), ws.path.display().to_string())
    };
    let (runtime, commands) = SessionRuntime::live(24, 80);
    let (kill_tx, _) = tokio::sync::watch::channel(false);
    let mut info = crate::test_support::test_session_info(
        session_id,
        "SQL Settings Clear",
        path_str.clone(),
        "running",
        created,
    );
    info.lifecycle = "alive".into();
    info.lifecycle_phase = "active".into();
    sql_state.sessions.lock().unwrap().insert(
        session_id.into(),
        SessionHandle {
            info,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime,
            terminal_attached: false,
            resume_in_progress: false,
            capacity: Default::default(),
            active_work_hook: false,
        },
    );
    let store = Arc::new(
        SessionStore::initialize(root, path_str.clone())
            .await
            .unwrap(),
    );
    let mut meta = crate::test_support::test_session_metadata(
        session_id,
        "SQL Settings Clear",
        path_str,
        "running",
        created,
        created,
    );
    meta.lifecycle = "alive".into();
    meta.lifecycle_phase = "active".into();
    store
        .create(serde_json::to_value(meta).unwrap())
        .await
        .unwrap();
    let writes = SessionWrites::bind(sql_state.clone(), store.clone()).unwrap();
    {
        use crate::metadata::{
            internal_mutations::InternalMutation, lifecycle_mutations::LifecycleMutation,
        };
        let _lane = store.runtime_lane(session_id).unwrap().lock_owned().await;
        store
            .mutate_internal(
                session_id.into(),
                created.into(),
                None,
                InternalMutation::Lifecycle(LifecycleMutation::Transition {
                    status: "killed".into(),
                    had_live_handle: true,
                    already_ending: false,
                    live_phase: Some("active".into()),
                    resume: None,
                    resumed_from: None,
                    timestamp: "2026-01-03T00:00:00Z".into(),
                }),
            )
            .await
            .unwrap();
        let finalized = store
            .mutate_internal(
                session_id.into(),
                created.into(),
                None,
                InternalMutation::Lifecycle(LifecycleMutation::Finalize {
                    snapshot: metadata::ObservedStatusSnapshotMetadata {
                        value: None,
                        source: "process".into(),
                        confidence: None,
                        observed_at: None,
                        attention_origin: None,
                    },
                    fallback_status: "killed".into(),
                    timestamp: "2026-01-03T00:00:01Z".into(),
                }),
            )
            .await
            .unwrap();
        let stored: metadata::SessionMetadata =
            serde_json::from_value(finalized.document.unwrap()).unwrap();
        let mut sessions = sql_state.sessions.lock().unwrap();
        let h = sessions.get_mut(session_id).unwrap();
        h.info.status = stored.status;
        h.info.lifecycle_phase = stored.lifecycle_phase;
        h.info.lifecycle = stored.lifecycle;
    }
    drop(commands);
    writes
        .capture_organization(session_id.into())
        .await
        .unwrap()
        .begin_delete()
        .await
        .unwrap();
    let deletion = writes
        .capture_deletion(session_id.into(), created.into())
        .await
        .unwrap();
    let before_settings = sql_state.capture_owner.snapshot_if_available().unwrap();
    let cleanup = deletion.clear_settings().await.unwrap();
    assert!(cleanup.files.is_ok());
    assert_eq!(
        sql_state.capture_owner.current_epoch(),
        before_settings.epoch + 1
    );
    assert_eq!(sql_state.capture_owner.in_flight_writers(), 0);
    assert_eq!(sql_state.capture_owner.uncertainty_reason(), None);

    // Fault-inject WouldBlock inside `clear_settings` by holding an exclusive
    // `workspace.json` edit guard: fails closed as WorkspaceMemoryWriteFailure.
    let held_edit = sql_state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .edit_workspace_memory()
        .unwrap();
    let deletion_blocked = writes
        .capture_deletion(session_id.into(), created.into())
        .await
        .unwrap();
    let blocked_cleanup = deletion_blocked.clear_settings().await.unwrap();
    drop(held_edit);
    assert!(blocked_cleanup.files.is_err());
    assert_eq!(sql_state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        sql_state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::WorkspaceMemoryWriteFailure)
    );
    store.close().await.unwrap();
}

#[tokio::test]
#[cfg(unix)]
async fn surfaces3_4_codex_and_non_codex_integration_mutations_enroll_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    git2::Repository::init(dir.path()).unwrap();
    std::fs::write(
        dir.path().join(".gitignore"),
        ".codex/hooks.json\n.claude/settings.local.json\n",
    )
    .unwrap();
    let home = tempfile::tempdir().unwrap();
    let _fake_home = FakeHome::set(home.path());

    let state = test_app_state_with_workspace(dir.path());
    {
        let mut ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
    }
    SessionApplication::new(state.clone())
        .set_active_harnesses(vec!["codex".into(), "claude-code".into()])
        .unwrap();

    let app = HarnessIntegrationApplication::new(state.clone());

    // Read-only inspect / list_workspace must NOT advance capture epoch.
    let before_inspect = state.capture_owner.current_epoch();
    let _ = app
        .inspect(IntegrationTarget::Harness("codex".into()))
        .await
        .unwrap();
    let _ = app.list_workspace().await.unwrap();
    assert_eq!(state.capture_owner.current_epoch(), before_inspect);

    // Non-Codex install (claude-code) writes ~/.orkworks/hook-scripts/* -> advances epoch.
    let before_claude = state.capture_owner.snapshot_if_available().unwrap();
    let claude_res = app
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "claude-code".into(),
            mutation: IntegrationMutation::Install,
        })
        .await
        .unwrap();
    let IntegrationInspection::Harness(claude_status) = claude_res else {
        panic!("expected harness status");
    };
    assert_eq!(
        claude_status.registration,
        IntegrationRegistration::Installed
    );
    assert_eq!(state.capture_owner.current_epoch(), before_claude.epoch + 1);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Pre-probe rejection (stale active_harness_revision) returns RevisionConflict
    // before `begin_mutation` is even reached (no epoch bump, no uncertainty).
    let codex_key = IntegrationKey {
        adapter_id: "codex".into(),
        target_id: "workspace".into(),
    };
    let before_pre_probe = state.capture_owner.current_epoch();
    let stale_err = app
        .mutate(IntegrationMutationRequest::Group {
            key: codex_key.clone(),
            mutation: IntegrationMutation::Install,
            expected: IntegrationRevisionExpectation {
                document_revision: state.harness_store.snapshot().unwrap().document_revision,
                active_harness_revision: 999,
                workspace_path: None,
            },
        })
        .await;
    assert!(matches!(
        stale_err,
        Err(IntegrationApplicationError::RevisionConflict(_))
    ));
    assert_eq!(state.capture_owner.current_epoch(), before_pre_probe);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Post-probe pre-effect rejection when IntegrationClaim is busy (`OwnedAction::capture`
    // returns `RevisionChanged` after `begin_mutation`): calls `abort_before_effect`,
    // advancing epoch without latching uncertainty.
    let held_claim = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .integration_metadata()
        .claim_codex_integration()
        .unwrap();
    let before_busy = state.capture_owner.current_epoch();
    let busy_res = app
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "codex".into(),
            mutation: IntegrationMutation::Install,
        })
        .await;
    assert!(busy_res.is_err());
    assert!(state.capture_owner.current_epoch() > before_busy);
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);
    drop(held_claim);

    // Clean Codex Install & Uninstall via OwnedAction advance epoch and drain cleanly.
    let before_codex = state.capture_owner.snapshot_if_available().unwrap();
    let codex_res = app
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "codex".into(),
            mutation: IntegrationMutation::Install,
        })
        .await
        .unwrap();
    let IntegrationInspection::Harness(codex_status) = codex_res else {
        panic!("expected harness status");
    };
    assert_eq!(
        codex_status.registration,
        IntegrationRegistration::Installed
    );
    assert_eq!(state.capture_owner.current_epoch(), before_codex.epoch + 1);
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Reconcile unreferenced Codex integration enrolls and advances epoch cleanly.
    let mut keys = BTreeSet::new();
    keys.insert(codex_key);
    let before_reconcile = state.capture_owner.current_epoch();
    let _cleanup = app
        .reconcile_unreferenced(keys, Some(dir.path().to_path_buf()))
        .await;
    assert!(state.capture_owner.current_epoch() > before_reconcile);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Post-reconcile failure (`.codex/hooks.json` replaced by a directory) latches Uncertain(IntegrationPartialFailure).
    let hooks_path = dir.path().join(".codex/hooks.json");
    let _ = std::fs::remove_file(&hooks_path);
    std::fs::create_dir_all(&hooks_path).unwrap();
    let failed_codex = app
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "codex".into(),
            mutation: IntegrationMutation::Install,
        })
        .await;
    assert!(failed_codex.is_err());
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::IntegrationPartialFailure)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn surface5_hook_observation_json_and_sql_hold_writer_drain_and_fail_closed() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    // 1. JSON path: record_codex_hook_observation pauses inside Claim::write via hold_next_write.
    let dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(dir.path());
    let session_id = "obs-json";
    let created = "2026-01-01T00:00:00Z";
    let root = {
        let mut ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        let mut meta = crate::test_support::test_session_metadata(
            session_id,
            "Codex Obs",
            dir.path().display().to_string(),
            "running",
            created,
            created,
        );
        meta.harness = "codex".into();
        ws.metadata.try_write_session(&meta).unwrap();
        ws.metadata.root_path()
    };

    let fingerprint = "a".repeat(64);
    let captured1 =
        crate::session_application::hook_observation::capture_for_json_test(&state, session_id);
    let mut pause = crate::metadata::hook_observation::testing::hold_next_write(root.clone());
    let app_for_task = SessionApplication::new(state.clone());
    let fp1 = fingerprint.clone();
    let before_write = state.capture_owner.snapshot_if_available().unwrap();
    let write_task = tokio::spawn(async move {
        app_for_task
            .record_codex_hook_observation(session_id, &fp1, Ok(captured1))
            .await
    });
    pause.entered().await;
    // While blocked in spawn_blocking Claim::write, writer drain MUST report WriterInFlight.
    assert_eq!(state.capture_owner.in_flight_writers(), 1);
    assert_eq!(
        state.capture_owner.snapshot_if_available(),
        Err(CaptureUnavailable::WriterInFlight)
    );
    pause.finish().await;
    write_task.await.unwrap().unwrap();
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(state.capture_owner.current_epoch(), before_write.epoch + 1);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);

    // Identical fingerprint write advances epoch again.
    let captured2 =
        crate::session_application::hook_observation::capture_for_json_test(&state, session_id);
    SessionApplication::new(state.clone())
        .record_codex_hook_observation(session_id, &fingerprint, Ok(captured2))
        .await
        .unwrap();
    assert_eq!(state.capture_owner.current_epoch(), before_write.epoch + 2);

    // Fault-inject write failure by replacing codex-hook-observation.json with a non-empty directory.
    let obs_path = root.join("codex-hook-observation.json");
    let _ = std::fs::remove_file(&obs_path);
    std::fs::create_dir_all(obs_path.join("blocker")).unwrap();
    let captured3 =
        crate::session_application::hook_observation::capture_for_json_test(&state, session_id);
    let write_err = SessionApplication::new(state.clone())
        .record_codex_hook_observation(session_id, &fingerprint, Ok(captured3))
        .await;
    assert!(write_err.is_err());
    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::HookObservationWriteFailure)
    );

    // 2. SQL path: report_native_identity -> finish_identity_observation holds WriterInFlight across spawn_blocking.
    let sql_dir = tempfile::tempdir().unwrap();
    let sql_state = test_app_state_with_workspace(sql_dir.path());
    let sql_id = "obs-sql";
    let sql_token = "stage2-sql-obs-token";
    let (sql_root, sql_path_str) = {
        let mut ws_guard = sql_state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        (ws.metadata.root_path(), ws.path.display().to_string())
    };
    let (mut runtime, _commands) = SessionRuntime::live(24, 80);
    let generation = runtime.run_generation();
    runtime.native_approval =
        Some(crate::runtime::codex_approval_application::NativeApprovalState::new(generation));
    let (kill_tx, _) = tokio::sync::watch::channel(false);
    let mut info = crate::test_support::test_session_info(
        sql_id,
        "SQL Codex Obs",
        sql_path_str.clone(),
        "running",
        created,
    );
    info.harness = Some("codex".into());
    info.harness_id = Some("codex".into());
    info.lifecycle = "alive".into();
    info.lifecycle_phase = "active".into();
    sql_state.sessions.lock().unwrap().insert(
        sql_id.into(),
        SessionHandle {
            info,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime,
            terminal_attached: false,
            resume_in_progress: false,
            capacity: Default::default(),
            active_work_hook: false,
        },
    );
    crate::runtime::terminal_runtime::set_workflow_report_token(sql_id, sql_token.into());
    let store = Arc::new(
        SessionStore::initialize(sql_root.clone(), sql_path_str.clone())
            .await
            .unwrap(),
    );
    let mut sql_meta = crate::test_support::test_session_metadata(
        sql_id,
        "SQL Codex Obs",
        sql_path_str,
        "running",
        created,
        created,
    );
    sql_meta.harness = "codex".into();
    sql_meta.lifecycle = "alive".into();
    sql_meta.lifecycle_phase = "active".into();
    store
        .create(serde_json::to_value(sql_meta).unwrap())
        .await
        .unwrap();
    let writes = SessionWrites::bind(sql_state.clone(), store.clone()).unwrap();
    let stamp = sql_state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .hook_observation_owner()
        .stamp();
    let mut sql_pause =
        crate::metadata::hook_observation::testing::hold_next_write(sql_root.clone());
    let before_sql = sql_state.capture_owner.snapshot_if_available().unwrap();
    let report = NativeIdentityReport {
        report: HarnessSessionReport {
            harness_session_id: "thread-stage2-1".into(),
            source: "codex_hook".into(),
            confidence: 0.95,
        },
        hook_fingerprint: Some("b".repeat(64)),
        observation_stamp: Some(stamp),
        session_start_source: None,
        session_start_event: None,
    };
    let writes_task = writes.clone();
    let sql_handle = tokio::spawn(async move {
        writes_task
            .report_native_identity(
                sql_id.into(),
                sql_token.into(),
                generation,
                report,
                Arc::new(AtomicBool::new(false)),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), sql_pause.entered())
        .await
        .expect("finish_identity_observation entered Claim::write");
    assert_eq!(sql_state.capture_owner.in_flight_writers(), 1);
    assert_eq!(
        sql_state.capture_owner.snapshot_if_available(),
        Err(CaptureUnavailable::WriterInFlight)
    );
    sql_pause.finish().await;
    let outcome = sql_handle.await.unwrap().unwrap();
    assert!(matches!(outcome, SqlIdentityOutcome::Accepted(_)));
    assert_eq!(sql_state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        sql_state.capture_owner.current_epoch(),
        before_sql.epoch + 1
    );
    assert_eq!(sql_state.capture_owner.uncertainty_reason(), None);

    // SQL write-failure fault injection: replace codex-hook-observation.json with a
    // non-empty directory so finish_identity_observation fails closed as HookObservationWriteFailure.
    let sql_obs_path = sql_root.join("codex-hook-observation.json");
    let _ = std::fs::remove_file(&sql_obs_path);
    std::fs::create_dir_all(sql_obs_path.join("blocker")).unwrap();
    let mut sql_err = Ok(SqlIdentityOutcome::Retry);
    for _ in 0..20 {
        let stamp2 = sql_state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .hook_observation_owner()
            .stamp();
        let report2 = NativeIdentityReport {
            report: HarnessSessionReport {
                harness_session_id: "thread-stage2-1".into(),
                source: "codex_hook".into(),
                confidence: 0.95,
            },
            hook_fingerprint: Some("c".repeat(64)),
            observation_stamp: Some(stamp2),
            session_start_source: None,
            session_start_event: None,
        };
        sql_err = writes
            .report_native_identity(
                sql_id.into(),
                sql_token.into(),
                generation,
                report2,
                Arc::new(AtomicBool::new(false)),
            )
            .await;
        if !matches!(sql_err, Ok(SqlIdentityOutcome::Retry)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        sql_err.is_err(),
        "expected SQL hook observation write error, got: {sql_err:?}"
    );
    assert_eq!(sql_state.capture_owner.in_flight_writers(), 0);
    assert_eq!(
        sql_state.capture_owner.uncertainty_reason(),
        Some(UncertaintyReason::HookObservationWriteFailure)
    );
    crate::runtime::terminal_runtime::clear_workflow_report_token(sql_id);
    store.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn surface6_probe_generation_and_multithreaded_lock_order_stress_zero_deadlock() {
    let dir = tempfile::tempdir().unwrap();
    let state = test_app_state_with_workspace(dir.path());
    let obs_session_id = "stress-codex-obs";
    {
        let mut ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        let mut meta = crate::test_support::test_session_metadata(
            obs_session_id,
            "Stress Codex Obs",
            dir.path().display().to_string(),
            "running",
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
        );
        meta.harness = "codex".into();
        ws.metadata.try_write_session(&meta).unwrap();
    }
    let env = state.capture_owner.startup_env().clone();
    let rt_handle = tokio::runtime::Handle::current();

    // Lock-free bump_harness_probe_generation invalidates prior snapshot.
    let snap0 = state.capture_owner.snapshot_if_available().unwrap();
    state.bump_harness_probe_generation();
    assert_eq!(state.capture_owner.current_epoch(), snap0.epoch + 1);
    assert_eq!(
        state.capture_owner.verify_publication(&snap0, &env),
        Err(CaptureUnavailable::EpochChanged)
    );

    // Multi-threaded lock-order stress across Root A (`projection_lock`:
    // `HarnessStore::mutate_at`, `set_active_harnesses`, `forget_session`,
    // `record_codex_hook_observation`), Root B (`HarnessStore::with_locked_snapshot`
    // -> `workspace.lock()`), `set_active_session`, lock-free probe bumps, and
    // continuous nonblocking capture-owner snapshot/verify observers.
    let start_barrier = Arc::new(Barrier::new(8));
    let done = Arc::new(AtomicBool::new(false));
    let (first_write_started, first_writer_active) = mpsc::channel();
    let (first_probe_finished, first_probe_done) = mpsc::channel();
    let iterations = 40usize;
    let deadline = Instant::now() + Duration::from_secs(15);

    // Thread 1: Root A HarnessStore::mutate_at under Level-0 MutationToken + projection_lock.
    let t1 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            for i in 0..iterations {
                let token = state
                    .capture_owner
                    .begin_mutation(MutationKind::HarnessStore);
                if i == 0 {
                    // Keep this mutation in flight for the first observer probe.
                    // The channel wait holds no store or projection lock.
                    first_write_started.send(()).unwrap();
                    first_probe_done
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("observer should probe the active writer");
                }
                let ok = {
                    let _projection = state.projection_lock.lock().unwrap();
                    let rev = state.harness_store.snapshot().unwrap().document_revision;
                    state
                        .harness_store
                        .mutate_at(&state.harness_catalog, rev, |doc| {
                            doc.overrides.insert(
                                "codex".into(),
                                crate::harness::definition::HarnessPatch {
                                    name: Some(format!("Codex {i}")),
                                    ..Default::default()
                                },
                            );
                            Ok(())
                        })
                        .is_ok()
                };
                if ok {
                    token.commit_clean();
                } else {
                    token.abort_before_effect();
                }
            }
        })
    };

    // Thread 2: Root B TaskmasterRuntime simulation (`with_locked_snapshot` -> `workspace.lock()`).
    let t2 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            for _ in 0..iterations {
                let _ = state.harness_store.with_locked_snapshot(|_snap| {
                    let _ws = state.workspace.lock().unwrap();
                    Ok::<(), std::io::Error>(())
                });
            }
        })
    };

    // Thread 3: Root A `set_active_harnesses` (`projection_lock -> transition_lock -> workspace.lock() -> edit`).
    let t3 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            let app = SessionApplication::new(state);
            for i in 0..iterations {
                let ids = if i % 2 == 0 {
                    vec!["codex".into()]
                } else {
                    vec!["claude-code".into()]
                };
                let _ = app.set_active_harnesses(ids);
            }
        })
    };

    // Thread 4: `set_active_session` (`workspace.lock() -> edit`).
    let t4 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            let app = SessionApplication::new(state);
            for i in 0..iterations {
                app.set_active_session(&format!("stress-{i}")).unwrap();
            }
        })
    };

    // Thread 5: lock-free `bump_harness_probe_generation()`.
    let t5 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            for _ in 0..iterations {
                state.bump_harness_probe_generation();
                std::thread::yield_now();
            }
        })
    };

    // Thread 6: Root A `forget_session` (`projection_lock -> workspace.lock() -> delete_session_evidence`).
    let t6 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        let rt = rt_handle.clone();
        std::thread::spawn(move || {
            barrier.wait();
            let app = SessionApplication::new(state);
            for i in 0..iterations {
                let _ = rt.block_on(app.forget_session(&format!("missing-stress-{i}")));
            }
        })
    };

    // Thread 7: Root A `record_codex_hook_observation` (`projection_lock -> workspace -> Claim::write`).
    let t7 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        let rt = rt_handle.clone();
        let fp = "d".repeat(64);
        std::thread::spawn(move || {
            barrier.wait();
            let app = SessionApplication::new(state.clone());
            for _ in 0..iterations {
                let captured = crate::session_application::hook_observation::capture_for_json_test(
                    &state,
                    obs_session_id,
                );
                let _ = rt.block_on(app.record_codex_hook_observation(
                    obs_session_id,
                    &fp,
                    Ok(captured),
                ));
            }
        })
    };

    // Thread 8: continuous nonblocking capture-owner observer.
    let t8 = {
        let state = state.clone();
        let barrier = start_barrier.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            barrier.wait();
            first_writer_active
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("writer should enter its first mutation");
            let first_probe = state.capture_owner.snapshot_if_available();
            first_probe_finished.send(()).unwrap();
            assert_eq!(first_probe, Err(CaptureUnavailable::WriterInFlight));

            while !done.load(Ordering::Acquire) {
                if let Ok(snap) = state.capture_owner.snapshot_if_available() {
                    let _ = state.capture_owner.verify_publication(&snap, &env);
                }
                std::thread::yield_now();
            }

            // Contentious snapshots may all be refused. Observe recovery
            // after the writer joins make the final quiet window deterministic.
            let snapshot = state
                .capture_owner
                .snapshot_if_available()
                .expect("observer should capture after the writers finish");
            state
                .capture_owner
                .verify_publication(&snapshot, &env)
                .expect("the recovered snapshot should verify");
        })
    };

    for handle in [t1, t2, t3, t4, t5, t6, t7] {
        handle.join().expect("stress writer thread panicked");
        assert!(
            Instant::now() < deadline,
            "lock-order stress exceeded bounded deadline"
        );
    }
    done.store(true, Ordering::Release);
    t8.join().expect("observer thread panicked");

    assert_eq!(state.capture_owner.in_flight_writers(), 0);
    assert_eq!(state.capture_owner.uncertainty_reason(), None);
    assert!(state.capture_owner.current_epoch() > snap0.epoch + (iterations as u64));
}
