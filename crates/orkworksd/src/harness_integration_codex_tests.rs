use super::*;
use crate::metadata::hook_observation::Admission;
use crate::test_support::isolated_git_fixture;
use std::path::PathBuf;
use std::time::Duration;

struct Fixture {
    codex: PathBuf,
    reporter: PathBuf,
    dir: tempfile::TempDir,
    state: Arc<crate::AppState>,
    owner: Arc<crate::metadata::hook_observation::Store>,
}

async fn fixture(test: &str) -> Option<Fixture> {
    let name = format!("harness_integration_application::tests::codex_scheduling::{test}");
    let home = isolated_git_fixture::home(
        &name,
        "orkworks-codex-scheduling-",
        "harness_integration_codex_tests.rs",
    )
    .await?;
    isolated_git_fixture::bind_installation_home(&home);
    let reporter_dir = home.join(".orkworks/hook-scripts");
    assert_eq!(
        super::super::reporter_assets().unwrap().stable_dir,
        reporter_dir
    );
    let reporter = reporter_dir.join("report-harness-event.sh");

    let dir = tempfile::tempdir_in(&home).unwrap();
    git2::Repository::init(dir.path()).unwrap();
    std::fs::write(dir.path().join(".gitignore"), ".codex/hooks.json\n").unwrap();
    let state = application_fixture_state(dir.path(), &["codex"]);
    let bin = home.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let codex = bin.join("codex");
    install_version_probe(
        &state,
        "codex",
        &codex,
        "#!/bin/sh\nprintf 'codex-cli 0.150.1\\n'\n",
        None,
    );
    SessionApplication::new(state.clone())
        .set_active_harnesses(vec!["codex".into()])
        .unwrap();
    let owner = {
        let mut ws = state.workspace.lock().unwrap();
        let ws = ws.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            crate::workspace_runtime::WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        ws.metadata.hook_observation_owner()
    };
    Some(Fixture {
        codex,
        reporter,
        dir,
        state,
        owner,
    })
}
fn request() -> IntegrationMutationRequest {
    IntegrationMutationRequest::Harness {
        harness_id: "codex".into(),
        mutation: IntegrationMutation::Install,
    }
}
// An independent OS watchdog must release the file owner even if the executor
// itself is incorrectly blocked by the adapter.
async fn stalled_clear(test: &str, route: &str) {
    let Some(fixture) = fixture(test).await else {
        return;
    };
    let state = fixture.state.clone();
    let owner = fixture.owner.clone();
    if route == "cleanup" {
        HarnessIntegrationApplication::new(state.clone())
            .mutate(IntegrationMutationRequest::Harness {
                harness_id: "codex".into(),
                mutation: IntegrationMutation::Install,
            })
            .await
            .unwrap();
        SessionApplication::new(state.clone())
            .set_active_harnesses(vec![])
            .unwrap();
    }
    owner
        .write(&crate::metadata::CodexHookObservation {
            fingerprint: "a".repeat(64),
            observed_at: "2026-01-01T00:00:00Z".into(),
        })
        .unwrap();
    let old = owner.stamp();
    let Admission::Claimed(held) = owner.stamp().try_claim() else {
        panic!("file owner should be free");
    };
    let checking = state.clone();
    let watchdog = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let entered = loop {
            if matches!(old.clone().try_claim(), Admission::Obsolete) {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let projection_available = checking.projection_lock.try_lock().is_ok();
        let workspace_available = checking.workspace.try_lock().is_ok();
        drop(held);
        (entered, projection_available, workspace_available)
    });
    let app = HarnessIntegrationApplication::new(state.clone());
    let key = IntegrationKey {
        adapter_id: "codex".into(),
        target_id: "workspace".into(),
    };
    let result = match route {
        "install" | "uninstall" => app
            .mutate(IntegrationMutationRequest::Harness {
                harness_id: "codex".into(),
                mutation: if route == "install" {
                    IntegrationMutation::Install
                } else {
                    IntegrationMutation::Uninstall
                },
            })
            .await
            .unwrap(),
        "repair" | "group-uninstall" => app
            .mutate(grouped_request(
                &state,
                key.clone(),
                if route == "repair" {
                    IntegrationMutation::Repair
                } else {
                    IntegrationMutation::Uninstall
                },
            ))
            .await
            .unwrap(),
        "cleanup" => {
            let mut response = app
                .reconcile_unreferenced(BTreeSet::from([key]), None)
                .await;
            assert_eq!(response.status, "complete");
            IntegrationInspection::Group(response.outcomes.pop().unwrap())
        }
        _ => unreachable!(),
    };
    let (entered, projection_available, workspace_available) = watchdog.join().unwrap();
    assert!(
        entered,
        "the real install did not reach observation clearing"
    );
    assert!(
        projection_available,
        "install retained the projection guard while waiting for the observation file"
    );
    assert!(
        workspace_available,
        "install retained the workspace guard while waiting for the observation file"
    );
    let status = match result {
        IntegrationInspection::Harness(status) => status,
        IntegrationInspection::Group(group) => group.status,
    };
    let registration = if matches!(route, "install" | "repair") {
        IntegrationRegistration::Installed
    } else {
        IntegrationRegistration::Absent
    };
    assert_eq!(status.registration, registration);
    if registration == IntegrationRegistration::Installed {
        assert_eq!(status.activation, IntegrationActivation::NeedsTrust);
    }
    assert!(
        owner.read().is_none(),
        "the clear must remove the original observation"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_install_waits_for_file_owner_without_application_guards() {
    stalled_clear(
        "codex_settings_install_waits_for_file_owner_without_application_guards",
        "install",
    )
    .await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_absent_uninstall_waits_without_application_guards() {
    stalled_clear(
        "codex_settings_absent_uninstall_waits_without_application_guards",
        "uninstall",
    )
    .await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_group_repair_waits_without_application_guards() {
    stalled_clear(
        "codex_settings_group_repair_waits_without_application_guards",
        "repair",
    )
    .await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_group_uninstall_waits_without_application_guards() {
    stalled_clear(
        "codex_settings_group_uninstall_waits_without_application_guards",
        "group-uninstall",
    )
    .await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_cleanup_waits_without_application_guards() {
    stalled_clear(
        "codex_settings_cleanup_waits_without_application_guards",
        "cleanup",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_rejects_same_path_owner_replacement_during_probe() {
    let Some(fixture) =
        fixture("codex_settings_rejects_same_path_owner_replacement_during_probe").await
    else {
        return;
    };
    let changing = fixture.state.clone();
    let mut app = HarnessIntegrationApplication::new(fixture.state.clone());
    app.probe_revalidation_hook = Some(Arc::new(move |_| {
        let mut ws = changing.workspace.lock().unwrap();
        let ws = ws.as_mut().unwrap();
        ws.metadata = crate::metadata::MetadataStore::new(&ws.metadata.root_path());
    }));
    let result = app.mutate(request()).await;
    assert!(
        matches!(result, Err(IntegrationApplicationError::WorkspaceChanged)),
        "same-path replacement was admitted: {result:?}"
    );
    assert!(!fixture.dir.path().join(".codex/hooks.json").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_rejects_same_path_owner_replacement_in_grouped_probe() {
    let Some(fixture) =
        fixture("codex_settings_rejects_same_path_owner_replacement_in_grouped_probe").await
    else {
        return;
    };
    let changing = fixture.state.clone();
    let mut app = HarnessIntegrationApplication::new(fixture.state.clone());
    let key = IntegrationKey {
        adapter_id: "codex".into(),
        target_id: "workspace".into(),
    };
    let request = grouped_request(&fixture.state, key, IntegrationMutation::Install);
    app.probe_revalidation_hook = Some(Arc::new(move |_| {
        let mut ws = changing.workspace.lock().unwrap();
        let ws = ws.as_mut().unwrap();
        ws.metadata = crate::metadata::MetadataStore::new(&ws.metadata.root_path());
    }));
    let result = app.mutate(request).await;
    assert!(
        matches!(result, Err(IntegrationApplicationError::WorkspaceChanged)),
        "same-path replacement was admitted: {result:?}"
    );
    assert!(!fixture.dir.path().join(".codex/hooks.json").exists());
}

fn hold_clear(
    owner: &Arc<crate::metadata::hook_observation::Store>,
) -> (
    tokio::sync::oneshot::Receiver<bool>,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    let old = owner.stamp();
    let Admission::Claimed(held) = owner.stamp().try_claim() else {
        panic!("file owner should be free");
    };
    let (sent, entered) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let clearing = loop {
            if matches!(old.clone().try_claim(), Admission::Obsolete) {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let _ = sent.send(clearing);
        let _ = released.recv_timeout(Duration::from_secs(10));
        drop(held);
    });
    (entered, release, thread)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_overlap_is_bounded_and_retryable_after_completion() {
    let Some(fixture) =
        fixture("codex_settings_overlap_is_bounded_and_retryable_after_completion").await
    else {
        return;
    };
    let (entered, release, thread) = hold_clear(&fixture.owner);
    let state = fixture.state.clone();
    let first = tokio::spawn(async move {
        HarnessIntegrationApplication::new(state)
            .mutate(request())
            .await
    });
    assert!(entered.await.unwrap());
    let second = tokio::time::timeout(
        Duration::from_millis(250),
        HarnessIntegrationApplication::new(fixture.state.clone()).mutate(
            IntegrationMutationRequest::Harness {
                harness_id: "codex".into(),
                mutation: IntegrationMutation::Uninstall,
            },
        ),
    )
    .await;
    let _ = release.send(());
    thread.join().unwrap();
    first.await.unwrap().unwrap();
    assert!(
        matches!(
            second,
            Ok(Err(IntegrationApplicationError::Configuration(
                IntegrationError::RevisionChanged
            )))
        ),
        "overlapping action queued or executed: {second:?}"
    );
    let result = HarnessIntegrationApplication::new(fixture.state.clone())
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "codex".into(),
            mutation: IntegrationMutation::Uninstall,
        })
        .await
        .unwrap();
    let IntegrationInspection::Harness(status) = result else {
        panic!("expected harness status");
    };
    assert_eq!(status.registration, IntegrationRegistration::Absent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_cancelled_claim_keeps_lease_and_definitive_clear_on_old_workspace() {
    let Some(fixture) =
        fixture("codex_settings_cancelled_claim_keeps_lease_and_definitive_clear_on_old_workspace")
            .await
    else {
        return;
    };
    fixture
        .owner
        .write(&crate::metadata::CodexHookObservation {
            fingerprint: "a".repeat(64),
            observed_at: "before".into(),
        })
        .unwrap();
    let lease = Arc::downgrade(
        fixture
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .lease
            .as_ref()
            .unwrap(),
    );
    let (entered, release, thread) = hold_clear(&fixture.owner);
    let state = fixture.state.clone();
    let first = tokio::spawn(async move {
        HarnessIntegrationApplication::new(state)
            .mutate(request())
            .await
    });
    assert!(entered.await.unwrap());
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let replacement = tempfile::tempdir().unwrap();
    swap_workspace(&fixture.state, replacement.path());
    assert!(
        lease.upgrade().is_some(),
        "claimed old-workspace action lost its lease"
    );
    let _ = release.send(());
    thread.join().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while lease.upgrade().is_some() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    assert!(fixture.owner.read().is_none());
    assert!(fixture.dir.path().join(".codex/hooks.json").exists());
    assert!(!replacement.path().join(".codex/hooks.json").exists());
    assert!(
        fixture.owner.try_integration().is_some(),
        "completed action retained its admission slot"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_clear_failure_is_typed_after_config_commit_and_releases_admission() {
    let Some(fixture) =
        fixture("codex_settings_clear_failure_is_typed_after_config_commit_and_releases_admission")
            .await
    else {
        return;
    };
    let path = fixture
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .codex_hook_observation_path();
    std::fs::create_dir(&path).unwrap();
    let result = HarnessIntegrationApplication::new(fixture.state.clone())
        .mutate(request())
        .await;
    assert!(
        matches!(
            result,
            Err(IntegrationApplicationError::Configuration(
                IntegrationError::Io(_)
            ))
        ),
        "clear failure was acknowledged as success: {result:?}"
    );
    assert!(
        fixture.dir.path().join(".codex/hooks.json").exists(),
        "a clear error must not imply config rollback"
    );
    assert!(path.is_dir());
    assert!(fixture.owner.try_integration().is_some());
    std::fs::remove_dir(path).unwrap();
    let result = HarnessIntegrationApplication::new(fixture.state.clone())
        .mutate(IntegrationMutationRequest::Harness {
            harness_id: "codex".into(),
            mutation: IntegrationMutation::Uninstall,
        })
        .await
        .unwrap();
    let IntegrationInspection::Harness(status) = result else {
        panic!("expected harness status");
    };
    assert_eq!(status.registration, IntegrationRegistration::Absent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_unchanged_install_preserves_observed_trust() {
    let Some(fixture) = fixture("codex_settings_unchanged_install_preserves_observed_trust").await
    else {
        return;
    };
    let app = HarnessIntegrationApplication::new(fixture.state.clone());
    app.mutate(request()).await.unwrap();
    let observation = crate::metadata::CodexHookObservation {
        fingerprint: crate::harness::integrations::current_codex_hook_fingerprint(
            &fixture.reporter,
        )
        .unwrap(),
        observed_at: "before-repeat".into(),
    };
    fixture.owner.write(&observation).unwrap();
    let result = app.mutate(request()).await.unwrap();
    let IntegrationInspection::Harness(status) = result else {
        panic!("expected harness status");
    };
    assert_eq!(status.activation, IntegrationActivation::Active);
    assert_eq!(fixture.owner.read(), Some(observation));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_rejects_a_revoked_lease_after_probe() {
    let Some(fixture) = fixture("codex_settings_rejects_a_revoked_lease_after_probe").await else {
        return;
    };
    let changing = fixture.state.clone();
    let mut app = HarnessIntegrationApplication::new(fixture.state.clone());
    app.probe_revalidation_hook = Some(Arc::new(move |_| {
        changing.workspace.lock().unwrap().as_mut().unwrap().lease = None;
    }));
    assert!(matches!(
        app.mutate(request()).await,
        Err(IntegrationApplicationError::WorkspaceChanged)
    ));
    assert!(!fixture.dir.path().join(".codex/hooks.json").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_real_pty_input_continues_while_clear_waits() {
    use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
    use std::io::{Read, Write};
    let Some(fixture) = fixture("codex_settings_real_pty_input_continues_while_clear_waits").await
    else {
        return;
    };
    let id = "settings-input";
    let created = "2026-01-01T00:00:00Z";
    let (runtime, mut commands) = SessionRuntime::live(24, 80);
    let mut info = crate::test_support::test_session_info(
        id,
        "Input",
        fixture.dir.path().display().to_string(),
        "running",
        created,
    );
    info.lifecycle = "alive".into();
    info.lifecycle_phase = "active".into();
    let mut metadata = crate::test_support::test_session_metadata(
        id,
        "Input",
        fixture.dir.path().display().to_string(),
        "running",
        created,
        created,
    );
    metadata.lifecycle = "alive".into();
    metadata.lifecycle_phase = "active".into();
    fixture
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .try_write_session(&metadata)
        .unwrap();
    fixture.state.sessions.lock().unwrap().insert(
        id.into(),
        crate::SessionHandle {
            info,
            runtime,
            kill_tx: tokio::sync::watch::channel(false).0,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            terminal_attached: false,
            resume_in_progress: false,
            capacity: Default::default(),
            active_work_hook: false,
        },
    );
    let (entered, release, thread) = hold_clear(&fixture.owner);
    let state = fixture.state.clone();
    let install = tokio::spawn(async move {
        HarnessIntegrationApplication::new(state)
            .mutate(request())
            .await
    });
    assert!(entered.await.unwrap());
    let pair = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut child = pair
        .slave
        .spawn_command(portable_pty::CommandBuilder::new("/bin/cat"))
        .unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let (seen, observed) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut buf = [0; 4096];
        let mut bytes = Vec::new();
        while let Ok(count) = reader.read(&mut buf) {
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..count]);
            if bytes.windows(14).any(|part| part == b"settings-input") || bytes.len() > 16384 {
                break;
            }
        }
        let _ = seen.send(bytes);
    });
    let delivery = tokio::task::spawn_blocking(move || match commands.blocking_recv().unwrap() {
        RuntimeCommand::Input {
            data,
            accepted: Some(accepted),
        } => {
            let result = writer
                .write_all(data.as_bytes())
                .and_then(|()| writer.flush())
                .map_err(|_| ());
            let _ = accepted.send(result);
        }
        _ => panic!("expected ordinary input"),
    });
    let delivered = tokio::time::timeout(
        Duration::from_secs(1),
        crate::runtime::terminal_runtime::submit_approved_input(
            &fixture.state,
            id,
            "settings-input\r".into(),
        ),
    )
    .await;
    let echoed = observed.recv_timeout(Duration::from_secs(1));
    let _ = child.kill();
    let _ = child.wait();
    drop(pair.master);
    reader.join().unwrap();
    delivery.await.unwrap();
    let _ = release.send(());
    thread.join().unwrap();
    install.await.unwrap().unwrap();
    assert_eq!(delivered.unwrap(), Ok(()));
    assert!(echoed
        .unwrap()
        .windows(14)
        .any(|part| part == b"settings-input"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_settings_cancelled_probe_never_admits_config_work() {
    let Some(fixture) = fixture("codex_settings_cancelled_probe_never_admits_config_work").await
    else {
        return;
    };
    let bin = fixture.codex.parent().unwrap();
    let entered = bin.join("entered");
    let release = bin.join("release");
    std::fs::write(
        &fixture.codex,
        r#"#!/bin/sh
fixture_dir=${0%/*}
: > "$fixture_dir/entered"
while [ ! -f "$fixture_dir/release" ]; do /bin/sleep 0.01; done
printf 'codex-cli 0.150.1\n'
"#,
    )
    .unwrap();
    let state = fixture.state.clone();
    let action = tokio::spawn(async move {
        HarnessIntegrationApplication::new(state)
            .mutate(request())
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !entered.exists() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    action.abort();
    assert!(action.await.unwrap_err().is_cancelled());
    std::fs::write(release, "").unwrap();
    // The real probe uses kill_on_drop; cancellation may terminate its child
    // before it writes anything else. Only application admission matters here.
    assert!(!fixture.dir.path().join(".codex/hooks.json").exists());
    assert!(fixture.owner.try_integration().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_reinstall_interleaving_blocks_stale_reports_before_and_during_clear_and_activates_fresh_report(
) {
    use crate::session_application::harness_reporting::{
        report_harness_session, HarnessReportOutcome, HarnessSessionReportCommand,
        HarnessSessionReportRequest,
    };

    let Some(fixture) = fixture("codex_reinstall_interleaving_blocks_stale_reports_before_and_during_clear_and_activates_fresh_report").await else {
        return;
    };
    let session_id = "codex-reinstall-race";
    let mut meta = crate::test_support::test_session_metadata(
        session_id,
        "Codex race",
        fixture.dir.path().display().to_string(),
        "running",
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    meta.harness = "codex".into();
    meta.lifecycle = "alive".into();
    meta.lifecycle_phase = "active".into();
    let root = {
        let ws = fixture.state.workspace.lock().unwrap();
        let ws = ws.as_ref().unwrap();
        ws.metadata.try_write_session(&meta).unwrap();
        ws.metadata.root_path()
    };

    let app = HarnessIntegrationApplication::new(fixture.state.clone());
    let IntegrationInspection::Harness(initial) = app.mutate(request()).await.unwrap() else {
        panic!("expected harness status");
    };
    assert_eq!(initial.activation, IntegrationActivation::NeedsTrust);

    let fingerprint =
        crate::harness::integrations::current_codex_hook_fingerprint(&fixture.reporter).unwrap();
    let report_cmd = |native_id: &str| HarnessSessionReportCommand {
        claude_jobs: None,
        id: session_id.into(),
        auth_token: None,
        req: HarnessSessionReportRequest {
            harness_session_id: native_id.into(),
            source: "codex_hook".into(),
            confidence: 0.98,
            hook_fingerprint: Some(fingerprint.clone()),
            session_start_source: None,
            session_start_event: None,
            prompt_hook_generation: None,
            session_start_observed_at: None,
        },
        reported_cwd: None,
        observation_stamp: None,
    };
    let inspect_activation = || async {
        let IntegrationInspection::Harness(status) = app
            .inspect(IntegrationTarget::Harness("codex".into()))
            .await
            .unwrap()
        else {
            panic!("expected harness status");
        };
        status.activation
    };

    // Baseline: matching hook observation transitions NeedsTrust -> Active.
    assert_eq!(
        report_harness_session(fixture.state.clone(), report_cmd("native-0")).await,
        HarnessReportOutcome::Ok
    );
    assert_eq!(inspect_activation().await, IntegrationActivation::Active);

    // Phase 1 (before reinstall): report captures pre-reinstall epoch while paused in target read,
    // reinstall rewrites hooks and clears trust, then the stale report resumes and must not reactivate.
    std::fs::remove_file(fixture.dir.path().join(".codex/hooks.json")).unwrap();
    let mut pre_read_pause =
        crate::session_application::hook_observation::testing::hold_next(root.clone());
    let state_before = fixture.state.clone();
    let before_cmd = report_cmd("native-before");
    let stale_before =
        tokio::spawn(async move { report_harness_session(state_before, before_cmd).await });
    tokio::time::timeout(Duration::from_secs(5), pre_read_pause.entered())
        .await
        .expect("pre-reinstall report did not enter target read");
    let IntegrationInspection::Harness(reinstalled_before) = app.mutate(request()).await.unwrap()
    else {
        panic!("expected harness status");
    };
    assert_eq!(
        reinstalled_before.activation,
        IntegrationActivation::NeedsTrust
    );
    drop(pre_read_pause);
    assert_eq!(stale_before.await.unwrap(), HarnessReportOutcome::Ok);
    assert!(
        fixture.owner.read().is_none(),
        "stale report captured before reinstall reactivated the rewritten installation"
    );
    assert_eq!(
        inspect_activation().await,
        IntegrationActivation::NeedsTrust
    );

    // Re-activate once so Phase 2 starts from an active observation before a second reinstall.
    assert_eq!(
        report_harness_session(fixture.state.clone(), report_cmd("native-active-1")).await,
        HarnessReportOutcome::Ok
    );
    assert_eq!(inspect_activation().await, IntegrationActivation::Active);

    // Phase 2 (during reinstall): install commits rewritten hooks and pauses inside Store::clear().
    // A report captured during clear() (before clear completes) resumes after clear finishes and
    // must NOT reactivate the rewritten installation.
    std::fs::remove_file(fixture.dir.path().join(".codex/hooks.json")).unwrap();
    let mut clear_pause = crate::metadata::hook_observation::testing::hold_next_clear(root.clone());
    let install_state = fixture.state.clone();
    let reinstall = tokio::spawn(async move {
        HarnessIntegrationApplication::new(install_state)
            .mutate(request())
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), clear_pause.entered())
        .await
        .expect("reinstall did not reach observation clear");

    let mut during_read_pause =
        crate::session_application::hook_observation::testing::hold_next(root.clone());
    let state_during = fixture.state.clone();
    let during_cmd = report_cmd("native-during");
    let stale_during =
        tokio::spawn(async move { report_harness_session(state_during, during_cmd).await });
    tokio::time::timeout(Duration::from_secs(5), during_read_pause.entered())
        .await
        .expect("during-clear report did not capture stamp");

    clear_pause.finish().await;
    let IntegrationInspection::Harness(reinstalled_during) = reinstall.await.unwrap().unwrap()
    else {
        panic!("expected harness status");
    };
    assert_eq!(
        reinstalled_during.activation,
        IntegrationActivation::NeedsTrust
    );
    drop(during_read_pause);
    assert_eq!(stale_during.await.unwrap(), HarnessReportOutcome::Ok);
    assert!(
        fixture.owner.read().is_none(),
        "report captured while reinstall clear was in flight reactivated the rewritten installation"
    );
    assert_eq!(
        inspect_activation().await,
        IntegrationActivation::NeedsTrust
    );

    // Phase 3 (after reinstall): a valid fresh report captured after reinstall completes
    // activates cleanly with no lost trust.
    assert_eq!(
        report_harness_session(fixture.state.clone(), report_cmd("native-fresh")).await,
        HarnessReportOutcome::Ok
    );
    assert_eq!(
        fixture
            .owner
            .read()
            .as_ref()
            .map(|obs| obs.fingerprint.as_str()),
        Some(fingerprint.as_str())
    );
    assert_eq!(inspect_activation().await, IntegrationActivation::Active);
}
