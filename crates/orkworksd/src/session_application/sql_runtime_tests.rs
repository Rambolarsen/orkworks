//! What a running session reports, against an activated SQL workspace where
//! every JSON record access refuses.
use super::*;
use crate::runtime::codex_hook_report_relay::{CodexHookReportRelay, MailboxReader};
use crate::runtime::observed_status::ProcessTransition;
use crate::runtime::terminal_runtime::{clear_workflow_report_token, set_workflow_report_token};
use crate::runtime::terminal_status::BlockedKind;
use crate::session_application::harness_reporting::{
    report_harness_session, HarnessReportOutcome, HarnessSessionReportCommand,
    HarnessSessionReportRequest,
};
use crate::session_application::sql_attention::tests::{
    authorise, withdraw_authority, Fixture, CREATED, GENERATION, TOKEN,
};
use crate::session_store::test_worker;
use serde_json::json;
use std::time::Duration;

async fn codex(id: &'static str) -> Fixture {
    let f = Fixture::new(id, "codex", None).await;
    f.live(|handle| handle.runtime.terminal_status_profile = Some(Profile::Codex));
    f
}

impl Fixture {
    fn generation(&self) -> u64 {
        self.live(|handle| handle.runtime.run_generation())
    }

    fn status(&self, status: Status) -> bool {
        let generation = self.generation();
        self.application
            .apply_terminal_status(self.id, generation, status)
    }

    fn commit_working(&self) -> bool {
        let generation = Some(self.generation());
        self.application.persist_process_transition(
            self.id,
            generation,
            ProcessTransition::CommittedWorking,
        )
    }

    fn shown(&self) -> Option<String> {
        self.live(|handle| handle.info.attention.clone())
    }

    fn capture(&self) -> PeonOutputCaptureIdentity {
        self.live(|handle| PeonOutputCaptureIdentity {
            input_generation: handle.runtime.next_prompt.input_revision(),
            min_revision: handle.runtime.min_peon_output_revision,
            first_revision: handle.runtime.min_peon_output_revision,
            last_revision: handle.runtime.peon_output_revision,
            runtime_instance_id: handle.runtime.identity().runtime_instance_id,
            run_generation: handle.runtime.run_generation(),
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_status_is_saved_and_shown_without_holding_up_the_driver() {
    let f = codex("sql-terminal-status").await;
    // Unknown says nothing until the terminal has shown a status.
    assert!(!f.status(Status::Unknown));
    let held = test_worker::pause(&f.store);
    assert!(f.status(Status::Blocked(BlockedKind::Permission)));
    f.live(|handle| {
        assert!(handle.runtime.terminal_status_active);
        assert_eq!(handle.info.attention, None);
    });
    drop(held);
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
    assert_eq!(saved.attention_origin(), "codex_terminal");
    assert_eq!(f.shown(), saved.attention);

    assert!(f.status(Status::Unknown));
    f.settled().await;
    let saved = f.record().await;
    assert_eq!((saved.observed_status, saved.attention), (None, None));
    assert_eq!(f.shown(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn next_prompt_requires_committed_codex_completion_in_sql() {
    let f = codex("sql-next-prompt").await;
    let ready = || f.live(|handle| crate::next_prompt::begin(handle).is_some());
    for status in [
        Status::Idle,
        Status::CodexDone,
        Status::Working,
        Status::Blocked(BlockedKind::Permission),
        Status::CodexDone,
        Status::Working,
        Status::Idle,
    ] {
        assert!(f.status(status));
        f.settled().await;
        assert!(!ready());
    }

    // A working status queued before done must count only once both are saved.
    let held = test_worker::pause(&f.store);
    assert!(f.status(Status::Working));
    assert!(f.status(Status::CodexDone));
    assert!(!ready());
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.observed_status.as_deref(), Some("idle"));
    assert!(ready());

    // A newer native status invalidates the old completion even before the save.
    let held = test_worker::pause(&f.store);
    assert!(f.status(Status::Working));
    assert!(!ready());
    drop(held);
    f.settled().await;
    assert!(!ready());

    // A done queued before typing cannot become fresh just because its SQL
    // commit gets a timestamp later than the input.
    let held = test_worker::pause(&f.store);
    assert!(f.status(Status::CodexDone));
    f.live(|handle| handle.runtime.next_prompt.input(chrono::Utc::now()));
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.observed_status.as_deref(), Some("idle"));
    assert!(!ready());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn next_prompt_requires_the_immediately_preceding_native_status_to_commit() {
    let f = codex("sql-next-prompt-missed-status").await;
    assert!(f.status(Status::Working));
    f.settled().await;
    let held = test_worker::pause(&f.store);
    assert!(f.status(Status::Blocked(BlockedKind::Permission)));
    // Let a save time out, then supersede its retry with done.
    tokio::time::sleep(Duration::from_millis(2300)).await;
    assert!(f.status(Status::CodexDone));
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.observed_status.as_deref(), Some("idle"));
    assert!(!f.live(|handle| crate::next_prompt::begin(handle).is_some()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_status_respects_the_users_choice_and_its_own_runtime() {
    let f = codex("sql-terminal-user").await;
    f.live(|handle| handle.info.provenance.attention_source = Some("user".into()));
    f.status(Status::Working);
    f.settled().await;
    assert_eq!(f.record().await.attention, None);

    f.live(|handle| handle.info.provenance.attention_source = None);
    let stale = f.generation() + 1;
    let apply = |generation| {
        f.application
            .apply_terminal_status(f.id, generation, Status::Working)
    };
    assert!(!apply(stale));
    // The tool can exit while the status waits for the store.
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    assert!(apply(f.generation()));
    held.entered().await;
    f.live(|handle| handle.info.lifecycle = "ended".into());
    drop(held);
    f.live(|handle| assert_eq!(handle.info.attention, None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_status_the_store_missed_is_saved_later_unless_replaced() {
    let f = codex("sql-terminal-retry").await;
    let blocked = Status::Blocked(BlockedKind::Permission);
    // Longer than a write may take, so the first attempt is given up.
    let expire = || tokio::time::sleep(Duration::from_millis(2300));
    let held = test_worker::pause(&f.store);
    f.status(blocked);
    expire().await;
    drop(held);
    f.until("retried status", |saved| {
        saved.attention.as_deref() == Some("needs_you")
    })
    .await;
    assert_eq!(f.shown().as_deref(), Some("needs_you"));

    let held = test_worker::pause(&f.store);
    f.status(Status::Working);
    expire().await;
    f.live(|handle| handle.runtime.attention_owner.accepted_write());
    let revision = {
        drop(held);
        f.settled().await;
        f.revision().await
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    f.settled().await;
    assert_eq!(f.revision().await, revision);
    assert_eq!(f.shown().as_deref(), Some("needs_you"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_marks_a_session_working_unless_newer_attention_is_saved() {
    let f = Fixture::new("sql-committed-working", "generic", None).await;
    assert!(f.commit_working());
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.observed_status.as_deref(), Some("working"));
    assert_eq!(f.shown().as_deref(), Some("working"));

    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    assert!(f.commit_working());
    let revision = f.revision().await;
    f.live(|handle| {
        handle.info.attention = Some("needs_you".into());
        handle.runtime.attention_owner.accepted_write();
    });
    drop(lane);
    f.settled().await;
    assert_eq!(f.revision().await, revision);
    assert_eq!(f.shown().as_deref(), Some("needs_you"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_time_only_moves_forward() {
    let f = Fixture::new("sql-recency", "generic", None).await;
    let generation = f.generation();
    f.application.bind_output_recency_store(f.id, generation);
    let target = || f.live(|handle| handle.runtime.output_recency_target(f.id).unwrap());
    let newest = "2026-02-02T00:00:00Z";
    for time in [newest, "2026-02-01T00:00:00Z", "not a time"] {
        f.application.persist_output_recency(target(), time.into());
    }
    let mut stale = target();
    stale.generation += 1;
    f.application
        .persist_output_recency(stale, "2026-03-01T00:00:00Z".into());
    f.settled().await;
    assert_eq!(f.record().await.last_output_at.as_deref(), Some(newest));
}

fn inference() -> peon::PeonInference {
    let found = json!({"observedStatus": "waiting_for_input", "needsUserInput": true,
        "detectedQuestion": "Which port?", "confidence": 0.8,
        "harnessSessionId": "native-from-output"});
    let mut found = peon::parse_inference(&found.to_string()).unwrap();
    found.harness_session_id = Some("native-from-output".into());
    found
}

async fn observe(
    f: &Fixture,
    view: &AttemptContextView,
    capture: &PeonOutputCaptureIdentity,
) -> Option<PeonInferencePersistenceResult> {
    let (view, capture) = (view.clone(), capture.clone());
    f.blocking(move |app| {
        let (found, checkpoint) = (inference(), Some("Moved the port"));
        app.persist_peon_observation(&view, &capture, Some(&found), None, checkpoint, CREATED)
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peon_findings_are_saved_shown_and_recorded() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-peon", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime);
    let result = observe(&f, &view, &f.capture()).await.unwrap();
    assert!(result.inference_persisted && !result.permanent_hold);
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.detected_question.as_deref(), Some("Which port?"));
    assert_eq!(saved.summary.as_deref(), Some("Moved the port"));
    let resume = saved.resume.unwrap();
    assert_eq!(
        resume.harness_session_id.as_deref(),
        Some("native-from-output")
    );
    assert_eq!(saved.harness_session_id_confidence, Some(0.5));
    f.live(|handle| {
        assert_eq!(handle.info.attention, saved.attention);
        assert_eq!(handle.info.summary, saved.summary);
        assert_eq!(handle.info.resume, Some(resume));
    });
    let events = f.events();
    let of = |kind: &str| {
        let kind = kind.to_owned();
        events
            .iter()
            .filter(move |event| event["type"] == kind.as_str())
    };
    assert_eq!(of("session.harness_session_captured").count(), 1);
    let checkpoint = of("peon.inference").next().unwrap();
    assert_eq!(checkpoint["summary"], "Moved the port");
    assert_eq!(checkpoint["source"], "peon");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peon_findings_overtaken_by_input_or_a_failed_store_publish_nothing() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-peon-stale", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime);
    let capture = f.capture();
    let revision = f.revision().await;
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let overtake = async {
        while f.places() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.live(|handle| handle.runtime.next_prompt.input(chrono::Utc::now()));
        drop(lane);
    };
    let (result, ()) = tokio::join!(observe(&f, &view, &capture), overtake);
    assert!(result.is_none());
    assert!(observe(&f, &view, &capture).await.is_none());
    assert_eq!(f.revision().await, revision);

    f.store.close().await.unwrap();
    let result = observe(&f, &view, &f.capture()).await.unwrap();
    assert!(!result.inference_persisted && !result.permanent_hold);
    f.live(|handle| assert_eq!(handle.info.summary, None));
    assert!(f.events().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peon_leaves_attention_to_the_terminal_status() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = codex("sql-peon-terminal").await;
    f.status(Status::Working);
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime);
    assert!(
        observe(&f, &view, &f.capture())
            .await
            .unwrap()
            .inference_persisted
    );
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.attention.as_deref(), Some("working"));
    assert_eq!(saved.attention_origin(), "codex_terminal");
    assert_eq!(saved.summary.as_deref(), Some("Moved the port"));
    assert_eq!(f.shown().as_deref(), Some("working"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peon_goes_on_to_newer_output_and_refines_a_terminal_title() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-peon-title", "generic", None).await;
    crate::runtime::terminal_runtime::record_terminal_input(&f.state, f.id, "fix the login\r");
    f.settled().await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime.clone());
    let capture = f.capture();
    let range = PeonObservationOutputRange {
        runtime_instance_id: runtime.runtime_instance_id,
        run_generation: runtime.run_generation,
        first_revision: capture.first_revision,
        last_revision: capture.last_revision,
    };
    let result = f
        .application
        .record_peon_workflow_observations(None, &view, &range, &[], &[]);
    assert!(result.output_range_completed && !result.accepted_observation);

    let epochs = f.state.peon.label_epochs.read().unwrap().clone();
    let epoch = epochs.get(f.id).copied().unwrap_or(0);
    let output = vec!["The callback drops the return URL".to_owned()];
    let queued = output.clone();
    assert!(
        f.blocking(move |app| app.queue_contextual_title(&view, &capture, epoch, &queued))
            .await
    );
    assert_eq!(
        f.state.peon.label_hint.read().unwrap()[f.id].context,
        output
    );
}

fn identity(id: &str, native: &str, source: &str) -> HarnessSessionReportCommand {
    HarnessSessionReportCommand {
        claude_jobs: None,
        id: id.into(),
        auth_token: Some(TOKEN.into()),
        req: HarnessSessionReportRequest {
            harness_session_id: native.into(),
            source: source.into(),
            confidence: 0.98,
            hook_fingerprint: None,
            session_start_source: None,
            session_start_event: None,
            prompt_hook_generation: (source == "claude_hook").then(|| GENERATION.into()),
            session_start_observed_at: None,
        },
        reported_cwd: None,
        observation_stamp: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reported_identity_is_saved_before_it_is_answered() {
    let f = Fixture::new("sql-identity", "claude-code", None).await;
    authorise(f.id, "native-one");
    let report =
        || report_harness_session(f.state.clone(), identity(f.id, "native-one", "claude_hook"));
    assert_eq!(report().await, HarnessReportOutcome::Ok);
    let resume = f.record().await.resume.unwrap();
    assert_eq!(resume.harness_session_id.as_deref(), Some("native-one"));
    f.live(|handle| assert_eq!(handle.info.resume, Some(resume)));
    // The same report again only renews its time.
    assert_eq!(report().await, HarnessReportOutcome::Ok);
    assert_eq!(f.events().len(), 1);

    let wrong = identity(f.id, "native-one", "codex_hook");
    let wrong = report_harness_session(f.state.clone(), wrong).await;
    assert_eq!(wrong, HarnessReportOutcome::BadRequest);

    // The hook gives up long before the store must answer. Its report counts.
    let held = test_worker::pause(&f.store);
    let another = identity(f.id, "native-one", "claude_hook");
    let another = HarnessSessionReportCommand {
        req: HarnessSessionReportRequest {
            confidence: 1.0,
            ..another.req
        },
        ..another
    };
    let report_later = report_harness_session(f.state.clone(), another);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), report_later)
            .await
            .is_err()
    );
    drop(held);
    f.until("identity its hook gave up on", |saved| {
        saved.harness_session_id_confidence == Some(1.0)
    })
    .await;

    f.store.close().await.unwrap();
    assert_eq!(report().await, HarnessReportOutcome::ServiceUnavailable);
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_without_a_native_plan_reports_through_its_mailbox() {
    let f = Fixture::new("sql-codex-mailbox", "codex", None).await;
    set_workflow_report_token(f.id, TOKEN.into());
    let relay = CodexHookReportRelay::new().unwrap();
    let name = format!("{}.json", uuid::Uuid::new_v4().simple());
    let report = relay.mailbox_path().join(name);
    let body = json!({"report": {"harnessSessionId": "codex-root", "source": "codex_hook",
        "confidence": 0.98, "hookFingerprint": "a".repeat(64)}});
    std::fs::write(&report, body.to_string()).unwrap();
    let (mut mailbox, generation) = (MailboxReader::new(relay), f.generation());

    let held = test_worker::pause(&f.store);
    let tick = mailbox.tick(f.state.clone(), f.id, TOKEN, generation);
    tokio::time::timeout(Duration::from_millis(500), tick)
        .await
        .expect("the PTY driver waited for the store");
    drop(held);
    mailbox
        .drain(f.state.clone(), f.id, TOKEN, generation)
        .await;
    assert!(!report.exists());
    let resume = f.record().await.resume.unwrap();
    assert_eq!(resume.harness_session_id.as_deref(), Some("codex-root"));
    f.live(|handle| assert_eq!(handle.info.resume, Some(resume)));
    clear_workflow_report_token(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_title_follows_only_the_identity_it_was_read_for() {
    let f = Fixture::new("sql-codex-title", "codex", None).await;
    set_workflow_report_token(f.id, TOKEN.into());
    let report = metadata::HarnessSessionReport {
        harness_session_id: "codex-title-root".into(),
        source: "codex_hook".into(),
        confidence: 0.98,
    };
    let submitted =
        f.application
            .submit_harness_report(f.id, report, None, None, true, Some(TOKEN));
    let completion = Arc::new(submitted.unwrap().finish().await.unwrap());
    let (runtime, schedule) = completion
        .reserve_codex_label_refresh(f.id, "codex-title-root")
        .unwrap();
    let crate::codex_session_store::LabelRefreshSchedule::Immediate(epoch) = schedule else {
        panic!("the first refresh is immediate");
    };
    let writes = f.application.sql_writes().unwrap();
    let save = |title: &str, epoch| {
        f.application.persist_codex_label_sql(
            &writes,
            f.id,
            "codex-title-root",
            title.into(),
            runtime.clone(),
            epoch,
            completion.clone(),
        )
    };
    assert!(!save("An older refresh", epoch + 1).await);
    assert!(save("Move the port", epoch).await);
    assert_eq!(f.record().await.label, "Move the port");
    f.live(|handle| {
        assert_eq!(handle.info.label, "Move the port");
        handle.info.resume.as_mut().unwrap().harness_session_id = Some("another-root".into());
    });
    assert!(!save("The old conversation", epoch).await);
    assert_eq!(f.record().await.label, "Move the port");
    clear_workflow_report_token(f.id);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_store_does_not_hold_up_terminal_output() {
    use crate::runtime::session_runtime::{
        start_session_runtime, RuntimeCommand, RuntimeEvent, SessionRuntime, SessionRuntimeLaunch,
    };
    let f = codex("sql-real-pty").await;
    let (runtime, control_rx) = SessionRuntime::live(24, 80);
    let (control, output) = (runtime.control_tx.clone(), runtime.output_tx.clone());
    let mut events = output.subscribe();
    let (kill, kill_rx) = tokio::sync::watch::channel(false);
    f.live(|handle| {
        handle.runtime = runtime;
        handle.kill_tx = kill.clone();
    });
    let generation = f.generation();
    f.application.bind_output_recency_store(f.id, generation);
    let script = r"import os, signal, tty
signal.alarm(20)
tty.setraw(0)
os.write(1, b'READY')
os.read(0, 1)
os.write(1, b'\x1b]7501;state=working:app=codex\x1b\\FIRST')
os.read(0, 1)
os.write(1, b'SECOND')
os.read(0, 1)";
    let launch = SessionRuntimeLaunch {
        id: f.id.into(),
        command: harness::CommandSpec {
            program: "/usr/bin/python3".into(),
            args: vec!["-u".into(), "-c".into(), script.into()],
            cwd: f._dir.path().display().to_string(),
        },
        initial_prompt: None,
        control_rx,
        output_tx: output,
        kill_rx,
        initial_size: PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    };
    start_session_runtime(f.state.clone(), launch)
        .await
        .unwrap();
    let mut seen = String::new();
    let mut until = async |text: &str| {
        let arrived = async {
            while !seen.contains(text) {
                if let RuntimeEvent::Output { chunk, .. } = events.recv().await.unwrap() {
                    seen.push_str(&String::from_utf8_lossy(&chunk));
                }
            }
        };
        // Less than any store deadline.
        tokio::time::timeout(Duration::from_secs(2), arrived)
            .await
            .unwrap_or_else(|_| panic!("the store held up {text}"));
    };
    let press = async || {
        let data = "x".into();
        let accepted = None;
        control
            .send(RuntimeCommand::Input { data, accepted })
            .await
            .unwrap();
    };
    until("READY").await;
    let held = test_worker::pause(&f.store);
    press().await;
    until("FIRST").await;
    press().await;
    until("SECOND").await;
    f.live(|handle| assert_eq!(handle.info.attention, None));
    drop(held);
    f.until("terminal status and output time", |saved| {
        saved.attention_origin() == "codex_terminal" && saved.last_output_at.is_some()
    })
    .await;
    assert_eq!(f.shown().as_deref(), Some("working"));
    kill.send(true).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_codex_report_waits_in_its_mailbox_while_the_store_is_away() {
    let f = Fixture::new("sql-codex-outage", "codex", None).await;
    set_workflow_report_token(f.id, TOKEN.into());
    let relay = CodexHookReportRelay::new().unwrap();
    let name = format!("{}.json", uuid::Uuid::new_v4().simple());
    let report = relay.mailbox_path().join(name);
    let body = json!({"report": {"harnessSessionId": "codex-root", "source": "codex_hook",
        "confidence": 0.98, "hookFingerprint": "a".repeat(64)}});
    std::fs::write(&report, body.to_string()).unwrap();
    f.store.close().await.unwrap();
    let (writes, cancelled) = (f.application.sql_writes().unwrap(), Arc::default());
    let generation = f.generation();
    let pass = relay.consume_ready_sql(f.state.clone(), f.id, TOKEN, generation, writes, cancelled);
    assert!(pass.await.storage_error.is_some());
    assert!(report.exists());
    clear_workflow_report_token(f.id);
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn claude_native_child_start_during_idle_save_restores_work() {
    use crate::metadata::attention_mutations::PromptStatus;
    use crate::runtime::prompt_authority::ClaudeJobs;
    let f = Fixture::new(
        "native-start-during-idle",
        "claude-code",
        Some("native-one"),
    )
    .await;
    authorise(f.id, "native-one");
    let runtime = f.live(|h| {
        h.runtime.claude_native = true;
        h.runtime.identity()
    });
    let id = f.id;
    let send = |status| {
        let run = runtime.clone();
        f.blocking(move |app| app.publish_claude(id, run, status, |_| true))
    };
    send(PromptStatus::Work).await;
    assert_eq!(f.shown().as_deref(), Some("working"));
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let start = async {
        held.entered().await;
        let mut job = identity(id, "native-one", "claude_jobs");
        job.req.prompt_hook_generation = Some(GENERATION.into());
        job.claude_jobs = Some((
            ClaudeJobs::SubagentStart {
                agent: "a".repeat(64),
            },
            None,
        ));
        assert_eq!(
            report_harness_session(f.state.clone(), job).await,
            HarnessReportOutcome::Accepted
        );
        drop(held);
    };
    tokio::join!(send(PromptStatus::Idle), start);
    f.until("active job after idle save", |m| {
        m.attention.as_deref() == Some("working")
    })
    .await;
    assert_eq!(f.shown().as_deref(), Some("working"));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_native_keeps_peon_descriptive() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new(
        "native-claude-descriptions",
        "claude-code",
        Some("native-one"),
    )
    .await;
    let runtime = f.live(|h| {
        h.runtime.claude_native = true;
        h.runtime.identity()
    });
    let id = f.id;
    let write = runtime.clone();
    f.blocking(move |app| {
        app.publish_claude(
            id,
            write,
            crate::metadata::attention_mutations::PromptStatus::Unknown,
            |_| true,
        )
    })
    .await;
    let (_attempt, view) = crate::runtime::peon_runtime::begin_test_attempt(&f.state, id, runtime);
    assert!(
        observe(&f, &view, &f.capture())
            .await
            .unwrap()
            .inference_persisted
    );
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.attention.as_deref(), Some("unknown"));
    assert_eq!(saved.summary.as_deref(), Some("Moved the port"));
    assert_eq!(f.shown(), saved.attention);
    assert!(saved.detected_question.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_reported_cwd_is_not_written_when_token_changes_during_sql_save() {
    struct ClearTokens<'a>(&'a [&'a str]);
    impl Drop for ClearTokens<'_> {
        fn drop(&mut self) {
            for id in self.0 {
                clear_workflow_report_token(id);
            }
        }
    }

    let f_rotate = Fixture::new("sql-antigravity-token-rotate", "antigravity", None).await;
    let f_revoke = Fixture::new("sql-antigravity-token-revoke", "antigravity", None).await;
    let _clear = ClearTokens(&[f_rotate.id, f_revoke.id]);
    set_workflow_report_token(f_rotate.id, TOKEN.into());
    set_workflow_report_token(f_revoke.id, TOKEN.into());

    // Seed an initial bound identity and reported_cwd on f_rotate.
    let mut initial = identity(f_rotate.id, "agy-root-1", "antigravity_hook");
    initial.reported_cwd = Some("/repo/initial".into());
    assert_eq!(
        report_harness_session(f_rotate.state.clone(), initial).await,
        HarnessReportOutcome::Ok
    );
    assert_eq!(
        f_rotate
            .state
            .peon
            .reported_cwd
            .read()
            .unwrap()
            .get(f_rotate.id)
            .map(String::as_str),
        Some("/repo/initial")
    );

    // Case 1: token rotates while finish() is pending on an IgnoredUnchanged report.
    let held_rotate = test_worker::pause(&f_rotate.store);
    let mut stale_rotate = identity(f_rotate.id, "agy-root-1", "antigravity_hook");
    stale_rotate.reported_cwd = Some("/repo/stale-rotate".into());
    let in_flight_rotate = report_harness_session(f_rotate.state.clone(), stale_rotate);
    tokio::pin!(in_flight_rotate);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(
        std::future::Future::poll(in_flight_rotate.as_mut(), &mut cx).is_pending(),
        "report must pass initial auth and suspend inside finish() while SQLite is paused"
    );
    set_workflow_report_token(f_rotate.id, "rotated-session-token".into());
    drop(held_rotate);
    assert_eq!(in_flight_rotate.await, HarnessReportOutcome::Ok);
    assert_eq!(
        f_rotate
            .state
            .peon
            .reported_cwd
            .read()
            .unwrap()
            .get(f_rotate.id)
            .map(String::as_str),
        Some("/repo/initial"),
        "rotating the report token during pending SQLite save must block stale reported_cwd"
    );

    // Case 2: token is revoked while finish() is pending on an initial Accepted report.
    let held_revoke = test_worker::pause(&f_revoke.store);
    let mut stale_revoke = identity(f_revoke.id, "agy-root-2", "antigravity_hook");
    stale_revoke.reported_cwd = Some("/repo/stale-revoke".into());
    let in_flight_revoke = report_harness_session(f_revoke.state.clone(), stale_revoke);
    tokio::pin!(in_flight_revoke);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(
        std::future::Future::poll(in_flight_revoke.as_mut(), &mut cx).is_pending(),
        "initial report must pass initial auth and suspend inside finish() while SQLite is paused"
    );
    clear_workflow_report_token(f_revoke.id);
    drop(held_revoke);
    assert_eq!(in_flight_revoke.await, HarnessReportOutcome::Ok);
    assert_eq!(
        f_revoke
            .record()
            .await
            .resume
            .and_then(|r| r.harness_session_id)
            .as_deref(),
        Some("agy-root-2")
    );
    assert!(
        f_revoke
            .state
            .peon
            .reported_cwd
            .read()
            .unwrap()
            .get(f_revoke.id)
            .is_none(),
        "revoking the report token during pending SQLite save must block stale reported_cwd"
    );
}
