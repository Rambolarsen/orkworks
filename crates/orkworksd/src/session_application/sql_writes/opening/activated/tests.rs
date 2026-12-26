use super::*;
use crate::metadata::session_storage::SessionStorage;
use crate::session_application::sql_writes::delete_recommendation_tests::recommendation;
use crate::session_application::WorkspaceSnapshot;
use crate::session_store::publish_staged_activation;
use std::collections::BTreeMap;
use std::path::PathBuf;

const CREATED: &str = "2026-01-01T00:00:00Z";
const REFUSED: SessionError =
    SessionError::Internal("workspace storage requires a compatible OrkWorks version or recovery");

/// A repository plus its metadata directory, switched to SQLite by the real
/// importer from JSON records.
pub(crate) struct Workspace {
    _repo: tempfile::TempDir,
    pub(crate) path: PathBuf,
    pub(crate) root: PathBuf,
}

fn session(id: &str, status: &str, workspace: &Path) -> metadata::SessionMetadata {
    let mut meta = crate::test_support::test_session_metadata(
        id,
        id,
        workspace.to_str().unwrap(),
        status,
        CREATED,
        CREATED,
    );
    let running = matches!(status, "running" | "creating");
    meta.lifecycle = if running { "alive" } else { "dead" }.into();
    meta.lifecycle_phase = if running { "active" } else { "ended" }.into();
    meta
}

pub(crate) fn activated(home: &Path, sessions: &[(&str, &str)]) -> Workspace {
    let repo = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(repo.path()).unwrap();
    let root = crate::workspace_runtime::fixture_workspace_metadata_dir(home, &path);
    let json = metadata::MetadataStore::new(&root);
    for (id, status) in sessions {
        json.try_write_session(&session(id, status, &path)).unwrap();
    }
    drop(json);
    let lease = WorkspaceLease::acquire(&root).unwrap();
    publish_staged_activation(&lease, &root, &path.to_string_lossy(), CREATED).unwrap();
    Workspace {
        _repo: repo,
        path,
        root,
    }
}

pub(crate) fn app() -> (tempfile::TempDir, Arc<AppState>) {
    let current = tempfile::tempdir().unwrap();
    let state = crate::test_support::test_app_state_with_workspace(current.path());
    (current, state)
}

async fn open(
    state: &Arc<AppState>,
    home: &Path,
    path: &Path,
) -> Result<WorkspaceSnapshot, SessionError> {
    SessionApplication::new(state.clone())
        .open_workspace_with_identity(
            WorkspaceIdentity::resolve(path).unwrap(),
            true,
            Some(home.to_path_buf()),
        )
        .await
}

pub(crate) fn current_path(state: &AppState) -> PathBuf {
    state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .path
        .clone()
}

pub(crate) fn current_store(state: &AppState) -> Arc<SessionStore> {
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace.as_ref().unwrap();
    assert_eq!(ws.metadata.session_storage(), SessionStorage::ActivatedSql);
    ws.metadata.sql_store().unwrap().clone()
}

fn legacy_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    ["sessions", "session-state"]
        .iter()
        .filter_map(|name| std::fs::read_dir(root.join(name)).ok())
        .flatten()
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), std::fs::read(path).unwrap()))
        .collect()
}

/// Leaves the session named "deleted" as a crash during its deletion would.
async fn interrupt_delete(ws: &Workspace) {
    let lease = Arc::new(WorkspaceLease::acquire(&ws.root).unwrap());
    let store = SessionStore::open_activated_workspace(
        ws.root.clone(),
        ws.path.to_string_lossy().into_owned(),
        lease.clone(),
    )
    .await
    .unwrap();
    store
        .begin_delete("deleted".into(), CREATED.into(), "1".into(), "0".into())
        .await
        .unwrap();
    store.close().await.unwrap();
    drop((store, lease));
    std::fs::create_dir_all(ws.root.join("events")).unwrap();
    std::fs::write(ws.root.join("events/deleted.ndjson"), "{}\n").unwrap();
}

async fn status(store: &SessionStore, id: &str) -> (String, String) {
    let value = store.get(id.into()).await.unwrap().unwrap();
    let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    (field("status"), field("lifecycle"))
}

/// Keeps a session's process alive for as long as the returned ends are held.
fn run_live(
    state: &AppState,
    id: &str,
    workspace: &Path,
) -> (
    tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    tokio::sync::watch::Receiver<bool>,
) {
    let (runtime, commands) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
    let (kill_tx, killed) = tokio::sync::watch::channel(false);
    let mut info = crate::test_support::test_session_info(
        id,
        id,
        workspace.to_string_lossy().into_owned(),
        "running",
        CREATED,
    );
    info.lifecycle = "alive".into();
    info.lifecycle_phase = "active".into();
    state.sessions.lock().unwrap().insert(
        id.into(),
        crate::SessionHandle {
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
    (commands, killed)
}

async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn open_ends_orphans_in_sql_and_leaves_the_json_records_alone() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(
        home.path(),
        &[
            ("orphan", "running"),
            ("starting", "creating"),
            ("done", "ended"),
        ],
    );
    let before = legacy_tree(&ws.root);
    assert_eq!(before.len(), 3);
    let (_current, state) = app();

    let snapshot = open(&state, home.path(), &ws.path).await.unwrap();

    assert_eq!(snapshot.canonical_path, ws.path.to_string_lossy());
    assert_eq!(current_path(&state), ws.path);
    let store = current_store(&state);
    for id in ["orphan", "starting"] {
        assert_eq!(status(&store, id).await.1, "dead", "{id}");
    }
    assert_eq!(status(&store, "done").await.0, "ended");
    assert_eq!(legacy_tree(&ws.root), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_session_left_running_is_ended_too() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("regressed", "running")]);
    rusqlite::Connection::open(ws.root.join("session-store/v1.sqlite"))
        .unwrap()
        .execute("UPDATE sessions SET state='archived'", [])
        .unwrap();
    let (_current, state) = app();

    open(&state, home.path(), &ws.path).await.unwrap();

    assert_eq!(status(&current_store(&state), "regressed").await.1, "dead");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_exits_while_its_workspace_opens_is_ended() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("exits", "running"), ("stays", "running")]);
    let (_current, state) = app();
    let _exits = run_live(&state, "exits", &ws.path);
    let _stays = run_live(&state, "stays", &ws.path);
    let identity = WorkspaceIdentity::resolve(&ws.path).unwrap();
    let prepared = prepare(&state, &identity, &ws.root).await.unwrap().unwrap();
    let (store, unsettled) = (prepared.store.clone(), prepared.unsettled.clone());
    assert_eq!(status(&store, "exits").await.0, "running");
    state.sessions.lock().unwrap().remove("exits");

    let application = SessionApplication::new(state.clone());
    let root = ws.root.clone();
    tokio::task::spawn_blocking(move || {
        application.open_workspace_inner(identity, Some(prepared), None, Some(&root))
    })
    .await
    .unwrap()
    .unwrap();
    let unsettled = std::mem::take(&mut *unsettled.lock().unwrap());
    let (_, before) = state.updates.status_and_enrichment_revisions();
    finish_startup(state.clone(), store.clone(), unsettled).await;
    // Clients read their rows before this background pass ended the session.
    assert_ne!(state.updates.status_and_enrichment_revisions().1, before);

    assert_eq!(status(&store, "exits").await.1, "dead");
    assert_eq!(status(&store, "stays").await.0, "running");
}

#[tokio::test(flavor = "multi_thread")]
async fn overlapping_opens_of_one_workspace_share_its_store() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("orphan", "running")]);
    let (_current, state) = app();

    let (first, second) = tokio::join!(
        open(&state, home.path(), &ws.path),
        open(&state, home.path(), &ws.path)
    );

    first.unwrap();
    second.unwrap();
    assert_eq!(status(&current_store(&state), "orphan").await.1, "dead");
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_releases_dead_handoffs_and_renames_old_rollup_files() {
    use crate::taskmaster::{Recommendation, RecommendationStatus};
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("target", "running")]);
    let records = ws.root.join("recommendations");
    std::fs::create_dir_all(&records).unwrap();
    let mut handoff = recommendation("handoff", "target");
    handoff.status = RecommendationStatus::Executing;
    handoff.target_session_id = Some("target".into());
    let rollup = format!("rollup:{}", "a".repeat(64));
    for record in [&handoff, &recommendation(&rollup, "target")] {
        std::fs::write(
            records.join(format!("{}.json", record.id)),
            serde_json::to_vec(record).unwrap(),
        )
        .unwrap();
    }
    let (_current, state) = app();

    open(&state, home.path(), &ws.path).await.unwrap();

    let read = || -> Recommendation {
        serde_json::from_slice(&std::fs::read(records.join("handoff.json")).unwrap()).unwrap()
    };
    drop(begin_opening(&ws.path).await);
    assert_eq!(read().status, RecommendationStatus::Proposed);
    assert_eq!(read().target_session_id, None);
    // Windows cannot have such a file: a colon in its name means something else.
    if cfg!(windows) {
        return;
    }
    assert!(!records.join(format!("{rollup}.json")).exists());
    assert_eq!(
        std::fs::read_dir(&records)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("rollup%3A")
            })
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn reopening_the_current_workspace_keeps_its_store_and_lease() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("done", "ended")]);
    let (_current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    let store = current_store(&state);
    let identity = |state: &AppState| {
        let workspace = state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .unwrap()
            .workflow_observations
            .instance_id()
    };
    let first = identity(&state);

    open(&state, home.path(), &ws.path).await.unwrap();

    // Retiring the first opening cancels work by this identity.
    assert_ne!(identity(&state), first);
    assert!(Arc::ptr_eq(&store, &current_store(&state)));
    assert_eq!(status(&store, "done").await.0, "ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn reopening_ends_a_session_that_exited_since_the_first_open() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("exits", "running")]);
    let (_current, state) = app();
    let _live = run_live(&state, "exits", &ws.path);
    open(&state, home.path(), &ws.path).await.unwrap();
    let store = current_store(&state);
    assert_eq!(status(&store, "exits").await.0, "running");
    state.sessions.lock().unwrap().remove("exits");

    open(&state, home.path(), &ws.path).await.unwrap();
    drop(begin_opening(&ws.path).await);

    assert_eq!(status(&store, "exits").await.1, "dead");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_store_is_replaced_only_after_leaving_the_workspace() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("done", "ended")]);
    let (current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    let stopped = current_store(&state);
    drop(begin_opening(&ws.path).await);
    stopped.close().await.unwrap();

    let reopened = open(&state, home.path(), &ws.path).await;
    assert_eq!(reopened.err(), Some(STORAGE_STOPPED));
    assert_eq!(current_path(&state), ws.path);

    open(&state, home.path(), current.path()).await.unwrap();
    open(&state, home.path(), &ws.path).await.unwrap();

    let store = current_store(&state);
    assert!(!Arc::ptr_eq(&stopped, &store));
    assert_eq!(status(&store, "done").await.0, "ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_will_not_close_does_not_block_later_opens() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("done", "ended")]);
    let (current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    drop(begin_opening(&ws.path).await);
    let store = current_store(&state);
    let stalled = crate::session_store::test_worker::pause(&store);
    assert!(matches!(store.close_briefly().await, Err(StoreError::Busy)));

    let reopened = open(&state, home.path(), &ws.path).await;

    assert_eq!(reopened.err(), Some(STORAGE_STOPPED));
    open(&state, home.path(), current.path()).await.unwrap();
    // The old worker still runs, so its lease must keep a second one out.
    let early = open(&state, home.path(), &ws.path).await;
    assert_eq!(early.err(), Some(SessionError::Conflict));
    drop(stalled);
    store.close().await.unwrap();
    drop(store);
    eventually("the old worker lets go", || {
        WorkspaceLease::acquire(&ws.root).is_ok()
    })
    .await;
    open(&state, home.path(), &ws.path).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_recovery_does_not_hold_up_another_workspace() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let stuck = activated(home.path(), &[]);
    let ws = activated(home.path(), &[("deleted", "ended")]);
    interrupt_delete(&ws).await;
    let hung = tokio::spawn(std::future::pending::<()>());
    let hung_task = hung.abort_handle();
    begin_opening(&stuck.path)
        .await
        .insert(stuck.path.clone(), hung);
    let (_current, state) = app();

    let started = std::time::Instant::now();
    open(&state, home.path(), &ws.path).await.unwrap();
    drop(begin_opening(&ws.path).await);
    assert!(started.elapsed() < RECOVERY_WAIT);

    let store = current_store(&state);
    let pending = store.pending_deletions(None, 10).await.unwrap().jobs;
    assert!(pending.is_empty());
    hung_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn preparing_on_a_stalled_disk_gives_up_as_busy() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("done", "ended")]);
    let (_current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    drop(begin_opening(&ws.path).await);
    let store = current_store(&state);
    let _stalled = crate::session_store::test_worker::pause(&store);
    let identity = WorkspaceIdentity::resolve(&ws.path).unwrap();
    let limit = std::time::Duration::from_millis(200);

    let prepared = prepare_within(limit, &state, &identity, &ws.root).await;

    assert_eq!(
        prepared.err(),
        Some(SessionError::Internal(
            "workspace storage is busy; try again"
        ))
    );
}

#[tokio::test]
async fn a_read_disturbed_by_writes_is_started_over_but_not_forever() {
    let attempts = &std::cell::Cell::new(0);
    let disturbed = |until: usize| {
        attempts.set(0);
        undisturbed(move || {
            attempts.set(attempts.get() + 1);
            let settled = attempts.get() > until;
            async move { settled.then_some(()).ok_or(StoreError::Conflict) }
        })
    };
    assert!(disturbed(2).await.is_ok());
    assert_eq!(attempts.get(), 3);
    assert!(matches!(
        disturbed(usize::MAX).await,
        Err(StoreError::Conflict)
    ));
    assert_eq!(attempts.get(), READ_ATTEMPTS);

    // A queue that drains shortly after must not use up every attempt first.
    let started = std::time::Instant::now();
    let drained = undisturbed(|| async move {
        (started.elapsed() > std::time::Duration::from_millis(100))
            .then_some(())
            .ok_or(StoreError::QueueFull)
    });
    assert!(drained.await.is_ok());
}

#[test]
fn busy_storage_is_not_reported_as_damage() {
    for error in [StoreError::Expired, StoreError::QueueFull, StoreError::Busy] {
        let reported = refused(Path::new("/metadata"), error);
        assert_eq!(
            reported,
            SessionError::Internal("workspace storage is busy; try again")
        );
    }
    assert_eq!(
        refused(Path::new("/metadata"), StoreError::Corrupt),
        REFUSED
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_metadata_directory_moved_behind_a_link_still_opens() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("orphan", "running"), ("deleted", "ended")]);
    interrupt_delete(&ws).await;
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("metadata");
    std::fs::rename(&ws.root, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &ws.root).unwrap();
    let (_current, state) = app();

    open(&state, home.path(), &ws.path).await.unwrap();

    drop(begin_opening(&ws.path).await);
    let store = current_store(&state);
    assert_eq!(status(&store, "orphan").await.1, "dead");
    let pending = store.pending_deletions(None, 10).await.unwrap().jobs;
    assert!(pending.is_empty());
    assert!(!moved.join("events/deleted.ndjson").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_away_settles_the_store_and_a_live_session_survives_the_return() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let first = activated(home.path(), &[("live", "running"), ("gone", "running")]);
    let second = activated(home.path(), &[("other", "running")]);
    let (current, state) = app();
    let _live = run_live(&state, "live", &first.path);
    open(&state, home.path(), &first.path).await.unwrap();
    let store = current_store(&state);
    assert_eq!(
        status(&store, "live").await,
        ("running".into(), "alive".into())
    );
    assert_eq!(status(&store, "gone").await.1, "dead");

    // SQL to SQL, then back to a JSON workspace.
    open(&state, home.path(), &second.path).await.unwrap();
    assert!(matches!(
        store.get("live".into()).await,
        Err(StoreError::Unavailable)
    ));
    assert_eq!(status(&current_store(&state), "other").await.1, "dead");
    open(&state, home.path(), current.path()).await.unwrap();
    for root in [&first.root, &second.root] {
        eventually("the lease of a left workspace is released", || {
            WorkspaceLease::acquire(root).is_ok()
        })
        .await;
    }

    open(&state, home.path(), &first.path).await.unwrap();
    let store = current_store(&state);
    assert_eq!(
        status(&store, "live").await,
        ("running".into(), "alive".into())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_blocked_state_keeps_the_current_workspace_and_releases_the_lease() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    type Damage = fn(&Path);
    let cases: [(&str, Damage); 9] = [
        ("restore fence", |root| {
            std::fs::write(root.join("restore-fence.json"), "{}").unwrap()
        }),
        ("unpublished restore fence", |root| {
            std::fs::write(root.join("restore-fence.json.tmp"), "{}").unwrap()
        }),
        ("missing marker", |root| {
            std::fs::remove_file(root.join("format.json")).unwrap()
        }),
        ("invalid marker", |root| {
            std::fs::write(root.join("format.json"), "{}").unwrap()
        }),
        ("unpublished marker", |root| {
            std::fs::write(root.join("format.json.tmp"), "{}").unwrap()
        }),
        ("staging artifact", |root| {
            std::fs::write(root.join("session-store/leftover.staging"), "").unwrap()
        }),
        ("missing database", |root| {
            std::fs::remove_file(root.join("session-store/v1.sqlite")).unwrap()
        }),
        ("corrupt database", |root| {
            std::fs::write(root.join("session-store/v1.sqlite"), "not sqlite").unwrap()
        }),
        ("marker mismatch", |root| {
            let path = root.join("format.json");
            let mut marker: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            marker["epoch"] = uuid::Uuid::new_v4().to_string().into();
            std::fs::write(path, serde_json::to_vec(&marker).unwrap()).unwrap()
        }),
    ];
    for (name, damage) in cases {
        let home = tempfile::tempdir().unwrap();
        let ws = activated(home.path(), &[("orphan", "running")]);
        damage(&ws.root);
        let before = legacy_tree(&ws.root);
        let (_current, state) = app();
        let path = current_path(&state);

        let result = open(&state, home.path(), &ws.path).await;

        assert_eq!(result.err(), Some(REFUSED), "{name}");
        assert_eq!(current_path(&state), path, "{name}");
        assert_eq!(legacy_tree(&ws.root), before, "{name}");
        eventually(name, || WorkspaceLease::acquire(&ws.root).is_ok()).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_lease_refuses_the_switch_before_any_session_is_ended() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("orphan", "running")]);
    let (_current, state) = app();
    let path = current_path(&state);
    let other_sidecar = WorkspaceLease::acquire(&ws.root).unwrap();

    let result = open(&state, home.path(), &ws.path).await;

    assert_eq!(result.err(), Some(SessionError::Conflict));
    assert_eq!(current_path(&state), path);
    drop(other_sidecar);
    open(&state, home.path(), &ws.path).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handoff_being_delivered_is_not_reported_as_another_owner() {
    use crate::http::session_handlers::{set_workspace_as, WorkspaceRequest};
    use crate::http::session_read_protocol::ClientSessionReadCapability::V2Only;
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("done", "ended")]);
    let (_current, state) = app();
    let before = current_path(&state);
    let request = || {
        let path = ws.path.to_string_lossy().into_owned();
        let request = WorkspaceRequest {
            workspace_identity: path.clone(),
            path,
        };
        set_workspace_as(state.clone(), request, V2Only, home.path())
    };
    let delivery = crate::session_application::RecommendationDeliveryGuard::new(&ws.path, "r");

    let refused = request().await;

    assert_eq!(refused.status(), 409);
    let body = axum::body::to_bytes(refused.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["reasonCode"], "workspace_busy");
    assert!(body["message"].as_str().unwrap().contains("recommendation"));
    assert_eq!(current_path(&state), before);
    drop(delivery);
    assert_eq!(request().await.status(), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_feature_a_switched_workspace_is_still_refused() {
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("orphan", "running")]);
    let (_current, state) = app();
    let path = current_path(&state);

    let result = SessionApplication::new(state.clone())
        .open_workspace_with_identity(
            WorkspaceIdentity::resolve(&ws.path).unwrap(),
            false,
            Some(home.path().to_path_buf()),
        )
        .await;

    assert_eq!(result.err(), Some(REFUSED));
    assert_eq!(current_path(&state), path);
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_prepared_for_a_workspace_that_was_left_are_not_adopted() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[]);
    let (current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    let identity = WorkspaceIdentity::resolve(&ws.path).unwrap();
    let prepared = prepare(&state, &identity, &ws.root).await.unwrap().unwrap();
    assert!(prepared.reused);
    open(&state, home.path(), current.path()).await.unwrap();
    let path = current_path(&state);

    let application = SessionApplication::new(state.clone());
    let root = ws.root.clone();
    let result = tokio::task::spawn_blocking(move || {
        application.open_workspace_inner(identity, Some(prepared), None, Some(&root))
    })
    .await
    .unwrap();

    assert_eq!(result.err(), Some(SessionError::Conflict));
    assert_eq!(current_path(&state), path);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_delete_completes_and_orphan_recommendations_go_on_restart() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("deleted", "ended"), ("kept", "ended")]);
    interrupt_delete(&ws).await;
    let records = ws.root.join("recommendations");
    std::fs::create_dir_all(&records).unwrap();
    for (id, cited) in [
        ("a", "deleted"),
        ("b", "never-imported"),
        ("c", "kept"),
        ("d", "not a session id"),
    ] {
        std::fs::write(
            records.join(format!("{id}.json")),
            serde_json::to_vec(&recommendation(id, cited)).unwrap(),
        )
        .unwrap();
    }
    let (_current, state) = app();

    open(&state, home.path(), &ws.path).await.unwrap();

    let store = current_store(&state);
    drop(begin_opening(&ws.path).await);
    assert!(store
        .pending_deletions(None, 10)
        .await
        .unwrap()
        .jobs
        .is_empty());
    assert!(store.get("deleted".into()).await.unwrap().is_none());
    assert!(!ws.root.join("events/deleted.ndjson").exists());
    assert!(!records.join("a.json").exists());
    assert!(!records.join("b.json").exists());
    assert!(!records.join("d.json").exists());
    assert!(records.join("c.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unavailable_store_never_reads_as_no_sessions() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let home = tempfile::tempdir().unwrap();
    let ws = activated(home.path(), &[("kept", "ended")]);
    let (_current, state) = app();
    open(&state, home.path(), &ws.path).await.unwrap();
    let store = current_store(&state);
    let writes = SessionWrites::bind(state.clone(), store.clone()).unwrap();
    drop(begin_opening(&ws.path).await);
    let record = ws.root.join("recommendations/b.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        serde_json::to_vec(&recommendation("b", "missing")).unwrap(),
    )
    .unwrap();
    store.close().await.unwrap();

    assert!(writes.recover_recommendations().await.is_err());
    finish_startup(state.clone(), store.clone(), Vec::new()).await;
    assert_eq!(store.notices().cleanup, Cleanup::Unavailable);
    assert!(record.exists());
    assert!(orphan_candidates(&store).await.is_err());
}
