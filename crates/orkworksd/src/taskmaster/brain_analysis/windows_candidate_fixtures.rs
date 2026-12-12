use super::*;
use crate::privacy_authority::{approve_taskmaster_review, prepare_taskmaster_review, Store};
use crate::providers::native_inference::RegisteredCodexBinding;
use crate::workspace_runtime::WorkspaceIdentity;
use std::io::Read;
use std::sync::mpsc;
use tokio::sync::oneshot;

static FIXTURE_OWNER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const WAIT: Duration = Duration::from_secs(15);
const CHILD: &str = "taskmaster::brain_analysis::tests::windows_candidate_fixtures::fixture_child";
const PAYLOAD: &str = "ORKWORKS_TEST_BRAIN_CANDIDATE_PAYLOAD";
const MARKER: &str = "ORKWORKS_TEST_BRAIN_CANDIDATE_MARKER";
const MODE: &str = "ORKWORKS_TEST_BRAIN_CANDIDATE_MODE";

#[test]
fn fixture_child() {
    let Some(marker) = std::env::var_os(MARKER) else {
        return;
    };
    let marker = PathBuf::from(marker);
    fs::write(&marker, std::process::id().to_string()).unwrap();
    let mode = std::env::var(MODE).unwrap_or_default();
    if mode == "hold" {
        std::thread::sleep(Duration::from_secs(45));
        return;
    }
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    assert!(!input.is_empty());
    if matches!(mode.as_str(), "descendant-closed" | "descendant-piped") {
        let descendant_marker = marker.with_extension("descendant");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", CHILD, "--nocapture"])
            .env(MODE, "hold")
            .env(MARKER, &descendant_marker)
            .stdin(Stdio::null());
        if mode == "descendant-closed" {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let mut descendant = command.spawn().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !descendant_marker.exists() {
            if std::time::Instant::now() >= deadline {
                let _ = descendant.kill();
                let _ = descendant.wait();
                panic!("fixture descendant did not start");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // The parent test observes and settles this member through its Job.
        drop(descendant);
    }
    let payload = fs::read_to_string(std::env::var_os(PAYLOAD).unwrap()).unwrap();
    println!("\n{payload}");
}

struct CandidateFixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    store: Arc<Store>,
    root: PathBuf,
    runtime: PathBuf,
    workspace: PathBuf,
    launch: Option<windows_candidate::NativeLaunch>,
    marker: PathBuf,
}

impl CandidateFixture {
    fn new(hold: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("workspace with spaces");
        fs::create_dir(&workspace).unwrap();
        let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
        let workspace = identity.canonical_path().to_path_buf();
        let mut state = test_state(&workspace);
        let root = {
            let mut guard = state.workspace.lock().unwrap();
            let selected = guard.as_mut().unwrap();
            let root = selected.metadata.root_path();
            selected.adopted_identity = Some(identity);
            selected.lease = Some(Arc::new(WorkspaceLease::acquire(&root).unwrap()));
            crate::workspace_runtime::write_origin_file_if_absent(&root, &workspace);
            root
        };
        let runtime = root.join("taskmaster");
        setup_runtime_with_bundle(&runtime, "codex", "gpt-5.4", false, "brain-5", 1);
        let user_data = temp.path().join("privacy");
        fs::create_dir(&user_data).unwrap();
        let store = Arc::new(Store::new(user_data));
        Arc::get_mut(&mut state)
            .unwrap()
            .providers
            .set_privacy_authority_for_tests(store.clone());
        let binding = RegisteredCodexBinding::fixture_with_selection(
            &std::env::current_exe().unwrap(),
            || true,
        )
        .unwrap();
        let executable = ResolvedCliExecutable::from_registered_codex(binding);
        let program = executable.launch_executable();
        *state
            .brain_analysis
            .test_candidate_executable
            .lock()
            .unwrap() = Some(executable);
        let review = prepare_taskmaster_review(&state, Purpose::TaskmasterManual).unwrap();
        approve_taskmaster_review(
            &state,
            Purpose::TaskmasterManual,
            serde_json::from_value(review["expectedRevision"].clone()).unwrap(),
            serde_json::from_value(review["reviewToken"].clone()).unwrap(),
        )
        .unwrap();

        let marker = temp.path().join("started");
        let payload = temp.path().join("output.jsonl");
        fs::write(&payload, format!("{}\n{}",
            json!({"type":"item.completed","item":{"type":"agent_message","text":valid_analysis_json(&[Some(3); 14], "Windows candidate")}}),
            json!({"type":"turn.completed"})
        )).unwrap();
        let mut command = Command::new(&program);
        crate::providers::set_inference_environment(&mut command);
        command.env(MARKER, &marker).env(PAYLOAD, &payload);
        if hold {
            command.env(MODE, "hold");
        }
        let launch = windows_candidate::NativeLaunch {
            program,
            args: ["--exact", CHILD, "--nocapture"]
                .into_iter()
                .map(Into::into)
                .collect(),
            cwd: workspace.clone(),
            env: command
                .get_envs()
                .filter_map(|(k, v)| v.map(|v| (k.to_owned(), v.to_owned())))
                .collect(),
        };
        Self {
            _temp: temp,
            state,
            store,
            root,
            runtime,
            workspace,
            launch: Some(launch),
            marker,
        }
    }

    fn start(&mut self, hooks: windows_candidate::Hooks) -> tokio::task::JoinHandle<()> {
        let (task, mut submitted) = oneshot::channel();
        let manager = &self.state.brain_analysis;
        *manager.test_candidate_route.lock().unwrap() = Some(windows_candidate::FixtureLaunch {
            launch: self.launch.take().unwrap(),
            hooks,
        });
        *manager.test_run_observer.lock().unwrap() = Some(TestRunObserver {
            task,
            publication: None,
        });
        let admission = manager.trigger_manual(self.state.clone(), self.runtime.clone());
        assert_eq!(admission.outcome, "started", "{admission:?}");
        submitted.try_recv().unwrap()
    }

    async fn registry_idle(&self) {
        tokio::time::timeout(WAIT, async {
            while self
                .state
                .brain_analysis
                .retention_preview_generation(&self.workspace, &self.root)
                .is_none()
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

fn pause() -> (
    windows_candidate::Pause,
    oneshot::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (started, reached) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    (
        windows_candidate::Pause { started, resume },
        reached,
        release,
    )
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_cancel_first_refuses_execution() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let mut fixture = CandidateFixture::new(false);
    let (gate, reached, release) = pause();
    let task = fixture.start(windows_candidate::Hooks {
        before_start: Some(gate),
        ..Default::default()
    });
    tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
    assert!(!fixture.marker.exists());
    assert!(
        fixture
            .state
            .brain_analysis
            .cancel(&fixture.state, &fixture.workspace)
            .cancelled
    );
    release.send(()).unwrap();
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
    fixture.registry_idle().await;
    assert!(!fixture.marker.exists());
    let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
    assert_eq!(
        report.current_run.unwrap().state,
        BrainAnalysisRunState::Cancelled
    );
    assert!(report.snapshots.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_abandoned_waiter_keeps_the_retired_lease() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let mut fixture = CandidateFixture::new(true);
    let (gate, reached, release) = pause();
    let task = fixture.start(windows_candidate::Hooks {
        after_resume: Some(gate),
        ..Default::default()
    });
    tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
    tokio::time::timeout(WAIT, async {
        while !fixture.marker.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        fixture
            .state
            .brain_analysis
            .cancel(&fixture.state, &fixture.workspace)
            .cancelled
    );
    let report_path = BrainAnalysisStore::open(&fixture.root).path();
    let report = fs::read(&report_path).unwrap();
    let retired = fixture.state.workspace.lock().unwrap().take();
    drop(retired);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(fixture
        .state
        .brain_analysis
        .retention_preview_generation(&fixture.workspace, &fixture.root)
        .is_none());
    assert_eq!(
        WorkspaceLease::acquire(&fixture.root)
            .err()
            .map(|error| error.kind()),
        Some(std::io::ErrorKind::WouldBlock)
    );
    release.send(()).unwrap();
    fixture.registry_idle().await;
    drop(WorkspaceLease::acquire(&fixture.root).unwrap());
    assert_eq!(fs::read(report_path).unwrap(), report);
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_publishes_after_positive_settlement() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let mut fixture = CandidateFixture::new(false);
    let task = fixture.start(windows_candidate::Hooks::default());
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
    fixture.registry_idle().await;
    let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
    assert_eq!(
        report.current_run.unwrap().state,
        BrainAnalysisRunState::Succeeded
    );
    assert_eq!(report.snapshots.len(), 1);
    assert!(fixture.marker.exists());
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_failed_assignment_and_panic_never_execute() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    for hooks in [
        windows_candidate::Hooks {
            fail_assignment: true,
            ..Default::default()
        },
        windows_candidate::Hooks {
            panic_after_create: true,
            ..Default::default()
        },
    ] {
        let mut fixture = CandidateFixture::new(false);
        let task = fixture.start(hooks);
        tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
        fixture.registry_idle().await;
        assert!(!fixture.marker.exists());
        let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
        assert_eq!(
            report.current_run.unwrap().state,
            BrainAnalysisRunState::Failed
        );
        assert!(report.snapshots.is_empty());
        // A candidate panic must leave shared route locks usable.
        prepare_taskmaster_review(&fixture.state, Purpose::TaskmasterManual).unwrap();
    }
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_unconfirmed_job_retains_admission_and_suppresses_output() {
    struct ReleaseQuery(Arc<AtomicBool>);
    impl Drop for ReleaseQuery {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let mut fixture = CandidateFixture::new(false);
    let hold = Arc::new(AtomicBool::new(true));
    let release = ReleaseQuery(hold.clone());
    let (gate, started, resume) = pause();
    let (refused, query_refused) = oneshot::channel();
    let task = fixture.start(windows_candidate::Hooks {
        after_resume: Some(gate),
        hold_job_query: Some(windows_candidate::JobQueryGate {
            hold,
            refused: Some(refused),
        }),
        ..Default::default()
    });
    tokio::time::timeout(WAIT, started).await.unwrap().unwrap();

    let mut competing = CandidateFixture::new(false);
    *competing
        .state
        .brain_analysis
        .test_candidate_route
        .lock()
        .unwrap() = Some(windows_candidate::FixtureLaunch {
        launch: competing.launch.take().unwrap(),
        hooks: windows_candidate::Hooks::default(),
    });
    let competing_report = BrainAnalysisStore::open(&competing.root);
    let report_before = competing_report.load().unwrap();
    let refused = competing
        .state
        .brain_analysis
        .trigger_manual(competing.state.clone(), competing.runtime.clone());
    assert_eq!(refused.outcome, "unavailable");
    assert!(refused.reason.unwrap().contains("candidate is busy"));
    assert_eq!(
        competing_report.load().unwrap().current_run,
        report_before.current_run
    );

    resume.send(()).unwrap();
    tokio::time::timeout(WAIT, query_refused)
        .await
        .unwrap()
        .unwrap();
    assert!(!task.is_finished());
    assert!(fixture
        .state
        .brain_analysis
        .retention_preview_generation(&fixture.workspace, &fixture.root)
        .is_none());
    drop(release);
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
    fixture.registry_idle().await;
    let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
    assert!(report.current_run.unwrap().state != BrainAnalysisRunState::Succeeded);
    assert!(report.snapshots.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_settles_descendants_after_the_leader_exits() {
    struct Sentinel(std::process::Child);
    impl Drop for Sentinel {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let sentinel_dir = tempfile::tempdir().unwrap();
    let mut sentinel = Sentinel(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD])
            .env(MODE, "hold")
            .env(MARKER, sentinel_dir.path().join("sentinel"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for mode in ["descendant-closed", "descendant-piped"] {
        let mut fixture = CandidateFixture::new(false);
        fixture
            .launch
            .as_mut()
            .unwrap()
            .env
            .push((MODE.into(), mode.into()));
        let (members, observed) = oneshot::channel();
        let task = fixture.start(windows_candidate::Hooks {
            remaining_job_members: Some(members),
            ..Default::default()
        });
        let count = tokio::time::timeout(WAIT, observed).await.unwrap().unwrap();
        assert!(count > 0);
        tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
        fixture.registry_idle().await;
        assert!(fixture.marker.with_extension("descendant").exists());
        assert!(sentinel.0.try_wait().unwrap().is_none());
        let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
        assert_eq!(
            report.current_run.unwrap().state,
            BrainAnalysisRunState::Succeeded
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_privacy_gate_orders_revocation_and_resume() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    for resume_first in [false, true] {
        let mut fixture = CandidateFixture::new(false);
        let (gate, reached, release) = pause();
        let hooks = if resume_first {
            windows_candidate::Hooks {
                after_resume: Some(gate),
                ..Default::default()
            }
        } else {
            windows_candidate::Hooks {
                before_start: Some(gate),
                ..Default::default()
            }
        };
        let task = fixture.start(hooks);
        tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
        let revision = fixture.store.inspect().unwrap().revision;
        fixture.store.revoke_all(revision).unwrap();
        release.send(()).unwrap();
        tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
        fixture.registry_idle().await;
        assert_eq!(fixture.marker.exists(), resume_first);
        let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
        assert_eq!(
            report.current_run.unwrap().state,
            BrainAnalysisRunState::Blocked
        );
        assert!(report.snapshots.is_empty());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn windows_candidate_deadline_expiring_while_suspended_refuses_resume() {
    let _fixture_owner = FIXTURE_OWNER.lock().await;
    let mut fixture = CandidateFixture::new(false);
    let timeout = Duration::from_secs(5);
    fixture.state.brain_analysis.set_test_timeout(Some(timeout));
    let (gate, reached, release) = pause();
    let task = fixture.start(windows_candidate::Hooks {
        before_resume: Some(gate),
        ..Default::default()
    });
    tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
    tokio::time::sleep(timeout).await;
    release.send(()).unwrap();
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
    fixture.registry_idle().await;
    assert!(!fixture.marker.exists());
    let report = BrainAnalysisStore::open(&fixture.root).load().unwrap();
    assert_eq!(
        report.current_run.unwrap().state,
        BrainAnalysisRunState::Failed
    );
    assert!(report.snapshots.is_empty());
}
