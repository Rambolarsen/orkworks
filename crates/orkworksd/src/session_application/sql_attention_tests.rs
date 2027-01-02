//! Runs the real writers against an activated SQL workspace, where every JSON
//! record access refuses. A writer that still used the file store fails here.
use super::*;
use crate::runtime::codex_approval_application::NativeApprovalState;
use crate::runtime::observed_status::{mark_committed_input_working_with_outcome, CommittedInput};
use crate::runtime::session_runtime::{RuntimeCommand, RuntimePromptKind, SessionRuntime};
use crate::runtime::terminal_runtime::{
    clear_workflow_report_token, record_terminal_input, set_workflow_report_token,
    submit_approved_input,
};
use crate::session_store::{test_worker, SessionStore};
use std::time::Duration;

pub(crate) const CREATED: &str = "2026-01-01T00:00:00Z";
pub(crate) const TOKEN: &str = "sql-attention-token";
pub(crate) const GENERATION: &str = "sql-attention-generation";

pub(crate) struct Fixture {
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) state: Arc<AppState>,
    pub(crate) store: Arc<SessionStore>,
    pub(crate) application: SessionApplication,
    pub(crate) id: &'static str,
    pub(crate) commands: tokio::sync::mpsc::Receiver<RuntimeCommand>,
}

pub(crate) fn live_handle(
    info: crate::session_types::SessionInfo,
) -> (SessionHandle, tokio::sync::mpsc::Receiver<RuntimeCommand>) {
    let (runtime, commands) = SessionRuntime::live(24, 80);
    let handle = SessionHandle {
        info,
        kill_tx: tokio::sync::watch::channel(false).0,
        output_buffer: peon::RingBuffer::new(200),
        scan_buf: String::new(),
        pending_work_signal: None,
        runtime,
        terminal_attached: false,
        resume_in_progress: false,
        capacity: Default::default(),
        active_work_hook: false,
    };
    (handle, commands)
}

impl Fixture {
    pub(crate) async fn new(id: &'static str, harness: &str, native: Option<&str>) -> Self {
        Self::new_with_dir(id, harness, native, tempfile::tempdir().unwrap()).await
    }

    pub(crate) async fn new_in(
        id: &'static str,
        harness: &str,
        native: Option<&str>,
        parent: &Path,
    ) -> Self {
        Self::new_with_dir(id, harness, native, tempfile::tempdir_in(parent).unwrap()).await
    }

    async fn new_with_dir(
        id: &'static str,
        harness: &str,
        native: Option<&str>,
        dir: tempfile::TempDir,
    ) -> Self {
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let (root, path) = {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            (
                ws.metadata.root_path(),
                ws.path.to_string_lossy().into_owned(),
            )
        };
        let store = SessionStore::initialize(root.clone(), path.clone());
        let store = Arc::new(store.await.unwrap());
        {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.lease = Some(Arc::new(WorkspaceLease::acquire(&root).unwrap()));
            ws.metadata =
                metadata::MetadataStore::with_storage(&root, SessionStorage::ActivatedSql);
            ws.metadata.attach_sql_store(store.clone());
        }
        let reader = {
            let workspace = state.workspace.lock().unwrap();
            workspace.as_ref().unwrap().metadata.session_reader()
        };
        let resume = native.map(|native| harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some(native.into()),
            latest_fallback: false,
            last_seen_at: Some(CREATED.into()),
        });
        let label = crate::session_types::placeholder_label(id);
        let mut meta = crate::test_support::test_session_metadata(
            id, &label, &path, "running", CREATED, CREATED,
        );
        meta.harness = harness.into();
        meta.cwd.clone_from(&path);
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.label_source = metadata::LabelSource::Placeholder;
        meta.resume.clone_from(&resume);
        let record = serde_json::to_value(&meta).unwrap();
        store.create(record).await.unwrap();
        let mut info = crate::test_support::test_session_info(id, &label, path, "running", CREATED);
        info.cwd.clone_from(&meta.cwd);
        info.harness = Some(harness.into());
        info.harness_id = Some(harness.into());
        info.lifecycle = "alive".into();
        info.lifecycle_phase = "active".into();
        info.resume = resume;
        info.provenance = meta.provenance.clone();
        info.metadata_source = Some(meta.metadata_source.clone());
        let (mut handle, commands) = live_handle(info);
        handle.runtime.bind_output_recency_store(reader);
        state.sessions.lock().unwrap().insert(id.into(), handle);
        Self {
            _dir: dir,
            application: SessionApplication::new(state.clone()),
            state,
            store,
            id,
            commands,
        }
    }

    /// Everything submitted earlier has finished once this returns.
    pub(crate) async fn settled(&self) {
        let writes = self.application.sql_writes().unwrap();
        let runtime = self.application.live_runtime(self.id).unwrap();
        let after = writes.submit(self.id, runtime, |_| Step::Done(()));
        after.finish().await.unwrap();
    }

    pub(crate) async fn record(&self) -> metadata::SessionMetadata {
        let record = self.store.get(self.id.into()).await.unwrap().unwrap();
        serde_json::from_value(record).unwrap()
    }

    pub(crate) async fn revision(&self) -> serde_json::Value {
        self.store.get(self.id.into()).await.unwrap().unwrap()["metadataRevision"].clone()
    }

    pub(crate) fn live<R>(&self, read: impl FnOnce(&mut SessionHandle) -> R) -> R {
        read(
            self.state
                .sessions
                .lock()
                .unwrap()
                .get_mut(self.id)
                .unwrap(),
        )
    }

    pub(crate) async fn blocking<R: Send + 'static>(
        &self,
        work: impl FnOnce(SessionApplication) -> R + Send + 'static,
    ) -> R {
        let application = SessionApplication::new(self.state.clone());
        tokio::task::spawn_blocking(move || work(application))
            .await
            .unwrap()
    }

    async fn override_with(
        &self,
        action: AttentionOverrideAction,
        choice: Option<ManualAttention>,
        stamp: Option<&str>,
    ) -> Result<SessionAttentionOverride, SessionError> {
        let (id, stamp) = (self.id, stamp.map(str::to_owned));
        let path = self._dir.path().canonicalize().unwrap();
        let path = path.to_string_lossy().into_owned();
        self.blocking(move |app| {
            app.session_attention_override(id, &path, action, choice, stamp.as_deref())
        })
        .await
    }

    async fn prompt(&self, event: &'static str, native: &'static str) -> Result<(), SessionError> {
        self.prompt_with_digest(event, native, None).await
    }

    async fn prompt_with_digest(
        &self,
        event: &'static str,
        native: &'static str,
        prompt: Option<crate::runtime::prompt_authority::ClaudePrompt>,
    ) -> Result<(), SessionError> {
        let id = self.id;
        let (kind, status) = match event {
            "Notification" => (Some("permission_prompt"), "waiting_for_input"),
            _ => (None, "working"),
        };
        self.blocking(move |app| {
            app.report_prompt_attention_with_effect(
                PromptAttentionRequest {
                    id,
                    source: "claude_hook",
                    event: Some(event),
                    notification_type: kind,
                    native_session_id: native,
                    status,
                    generation: Some(GENERATION),
                    observed_at: None,
                    cwd: None,
                    token: Some(TOKEN),
                },
                prompt,
            )
            .0
        })
        .await
    }

    async fn report(&self, status: &str, message: &str) -> Result<(), SessionError> {
        let signal = AttentionSignal {
            status: status.into(),
            message: Some(message.into()),
            plan_path: metadata::PlanPathUpdate::Unchanged,
            observed_at: None,
            cwd: None,
            source: None,
            event: None,
            hook_fingerprint: None,
            report_token: None,
        };
        self.application.report_attention(self.id, signal).await
    }

    /// A current summary, as an accepted Peon inference would leave it.
    pub(crate) async fn report_summary(&self, summary: &str) {
        let writes = self.application.sql_writes().unwrap();
        let runtime = self.application.live_runtime(self.id).unwrap();
        let report = AgentAttention {
            status: "working".into(),
            message: Some(summary.into()),
            plan_path: metadata::PlanPathUpdate::Unchanged,
            timestamp: CREATED.into(),
            source: "process".into(),
            confidence: 1.0,
            activate_work_hook: false,
        };
        let saved = writes.submit(self.id, runtime, move |_| {
            Step::Write(Write {
                intent: attention(AttentionMutation::Agent(report)),
                admitted: None,
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(|view, stored, _| {
                    let stored = stored.unwrap();
                    view.handle.info.summary.clone_from(&stored.summary);
                    view.handle.info.provenance = stored.provenance.clone();
                }),
                afterwards: None,
            })
        });
        saved.finish().await.unwrap();
    }

    /// Writes that hold or wait for this session's lane.
    pub(crate) fn places(&self) -> usize {
        Arc::strong_count(&self.store.session_lane(self.id).unwrap())
    }

    pub(crate) fn events(&self) -> Vec<serde_json::Value> {
        let workspace = self.state.workspace.lock().unwrap();
        let events = workspace.as_ref().unwrap().metadata.events_dir();
        let text = std::fs::read_to_string(events.join(format!("{}.ndjson", self.id)));
        text.unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub(crate) async fn until(
        &self,
        what: &str,
        done: impl Fn(&metadata::SessionMetadata) -> bool,
    ) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done(&self.record().await) {
            assert!(
                std::time::Instant::now() < deadline,
                "never reached: {what}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.settled().await;
    }
}

pub(crate) fn authorise(id: &str, native: &str) {
    set_workflow_report_token(id, TOKEN.into());
    registry().issue_with_native_id(id, "claude-code", GENERATION, Some(native));
}

pub(crate) fn withdraw_authority(id: &str) {
    registry().remove(id);
    clear_workflow_report_token(id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delivered_lines_are_saved_in_order_and_seed_the_label_once() {
    let f = Fixture::new("sql-topic", "generic", None).await;
    for line in [
        "fix the login redirect\r",
        "now add a regression test\r",
        "and update the changelog\r",
    ] {
        record_terminal_input(&f.state, f.id, line);
    }
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.label, "fix the login redirect");
    assert_eq!(
        saved.last_user_input.as_deref(),
        Some("and update the changelog")
    );
    assert_eq!(saved.attention.as_deref(), Some("working"));
    f.live(|handle| {
        assert_eq!(handle.info.label, "fix the login redirect");
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
    });
    let hints = f.state.peon.label_hint.read().unwrap();
    assert_eq!(hints[f.id].text, "fix the login redirect");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_topic_reset_follows_the_lines_before_it_and_drops_their_label_work() {
    let f = Fixture::new("sql-topic-reset", "generic", None).await;
    let held = test_worker::pause(&f.store);
    record_terminal_input(&f.state, f.id, "investigate the flaky build\r");
    assert!(f.application.reset_session_topic(f.id, None));
    drop(held);
    f.settled().await;
    let placeholder = crate::session_types::placeholder_label(f.id);
    assert_eq!(f.record().await.label, placeholder);
    f.live(|handle| assert_eq!(handle.info.label, placeholder));
    assert!(!f.state.peon.label_hint.read().unwrap().contains_key(f.id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_topic_reset_is_retried_after_the_store_stalls() {
    let f = Fixture::new("sql-topic-retry", "generic", None).await;
    record_terminal_input(&f.state, f.id, "investigate the flaky build\r");
    f.settled().await;
    let held = test_worker::pause(&f.store);
    assert!(f.application.reset_session_topic(f.id, None));
    test_worker::wait_for_internal(&f.store, f.id).await;
    // A newer line that could not rename the session does not end the retry.
    record_terminal_input(&f.state, f.id, "write the release notes\r");
    // Longer than a write may take, so the first attempt is given up.
    tokio::time::sleep(Duration::from_millis(2300)).await;
    f.live(|handle| assert_eq!(handle.info.label, "investigate the flaky build"));
    drop(held);
    let placeholder = crate::session_types::placeholder_label(f.id);
    f.until("retried topic reset", |saved| saved.label == placeholder)
        .await;
    f.settled().await;
    let line = f.record().await.last_user_input;
    assert_eq!(line.as_deref(), Some("write the release notes"));
    f.live(|handle| assert_eq!(handle.info.label, placeholder));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_store_does_not_delay_bytes_to_a_real_pty() {
    use std::io::{Read, Write as _};
    let mut f = Fixture::new("sql-stalled-pty", "generic", None).await;
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    record_terminal_input(&f.state, f.id, "first descriptive line\r");
    held.entered().await;
    let pair = portable_pty::native_pty_system()
        .openpty(PtySize {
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
    let mut terminal = pair.master.take_writer().unwrap();
    let (seen, observed) = std::sync::mpsc::channel();
    let reading = std::thread::spawn(move || {
        let (mut bytes, mut captured) = ([0; 4096], Vec::new());
        while let Ok(n) = reader.read(&mut bytes) {
            captured.extend_from_slice(&bytes[..n]);
            if n == 0 || String::from_utf8_lossy(&captured).contains("third") {
                break;
            }
        }
        let _ = seen.send(String::from_utf8_lossy(&captured).into_owned());
    });
    let (_, unused) = tokio::sync::mpsc::channel(1);
    let mut commands = std::mem::replace(&mut f.commands, unused);
    let delivery = tokio::task::spawn_blocking(move || {
        for _ in 0..2 {
            let Some(RuntimeCommand::Input { data, accepted }) = commands.blocking_recv() else {
                panic!("expected ordinary input");
            };
            let written = terminal.write_all(data.as_bytes()).map_err(|_| ());
            let _ = accepted.unwrap().send(written);
        }
        terminal
    });
    for line in ["second descriptive line\r", "third descriptive line\r"] {
        let sent = submit_approved_input(&f.state, f.id, line.into());
        let sent = tokio::time::timeout(Duration::from_secs(1), sent).await;
        assert_eq!(sent.expect("input waited for the store"), Ok(()));
    }
    let echoed = observed.recv_timeout(Duration::from_secs(1));
    let _ = child.kill();
    let _ = child.wait();
    drop(delivery.await.unwrap());
    drop(pair.master);
    reading.join().unwrap();
    let echoed = echoed.expect("the PTY did not echo while the store was stalled");
    assert!(echoed.contains("second") && echoed.contains("third"));
    // The saved record is not shown before the store finishes.
    f.live(|handle| assert_ne!(handle.info.label, "first descriptive line"));
    drop(held);
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.label, "first descriptive line");
    assert_eq!(
        saved.last_user_input.as_deref(),
        Some("third descriptive line")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_runtime_receives_nothing_and_its_queued_writes_are_dropped() {
    let f = Fixture::new("sql-replaced", "generic", None).await;
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let writes = f.application.sql_writes().unwrap();
    let runtime = f.application.live_runtime(f.id).unwrap();
    let topic = |line: &str| {
        let intent = attention(AttentionMutation::UserInputTopic {
            line: line.into(),
            label_worthy: true,
            summary: None,
        });
        move |_: &mut View<'_>| {
            Step::Write(Write {
                intent,
                admitted: None,
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(publish_topic),
                afterwards: None,
            })
        }
    };
    let executing = writes.submit(f.id, runtime.clone(), topic("already executing"));
    held.entered().await;
    let queued = writes.submit(f.id, runtime, topic("still queued"));
    let info = f.live(|handle| handle.info.clone());
    let (replacement, _commands) = live_handle(info);
    let previous = f
        .state
        .sessions
        .lock()
        .unwrap()
        .insert(f.id.into(), replacement);
    drop(held);
    assert!(matches!(
        executing.finish().await,
        Err(WriteFailure::Detached)
    ));
    assert!(matches!(
        queued.finish().await,
        Err(WriteFailure::Superseded)
    ));
    let saved = f.record().await;
    assert_eq!(saved.last_user_input.as_deref(), Some("already executing"));
    let placeholder = crate::session_types::placeholder_label(f.id);
    f.live(|handle| assert_eq!(handle.info.label, placeholder));
    drop(previous);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_ticket_withdraws_the_write_but_detaching_keeps_it() {
    let f = Fixture::new("sql-cancel", "generic", None).await;
    let before = f.revision().await;
    let held = test_worker::pause(&f.store);
    let writes = f.application.sql_writes().unwrap();
    let submit = |line: &'static str| {
        let runtime = f.application.live_runtime(f.id).unwrap();
        writes.submit(f.id, runtime, move |_| {
            Step::Write(Write {
                intent: attention(AttentionMutation::UserInputTopic {
                    line: line.into(),
                    label_worthy: false,
                    summary: None,
                }),
                admitted: None,
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(publish_topic),
                afterwards: None,
            })
        })
    };
    let dropped = submit("dropped");
    test_worker::wait_for_internal(&f.store, f.id).await;
    drop(dropped);
    drop(held);
    f.settled().await;
    assert_eq!(f.revision().await, before);
    submit("detached").detach();
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.last_user_input.as_deref(), Some("detached"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_store_changes_nothing_on_screen() {
    let f = Fixture::new("sql-failed", "generic", None).await;
    f.live(|handle| {
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
    });
    f.store.close().await.unwrap();
    f.application.apply_idle_timeout(f.id, None);
    record_terminal_input(&f.state, f.id, "describe the new endpoint\r");
    let choice = Some(ManualAttention::Blocked);
    let refused = f.override_with(AttentionOverrideAction::Set, choice, None);
    assert_eq!(
        refused.await,
        Err(SessionError::Internal(
            "Could not save session status override."
        ))
    );
    let reported = f.report("blocked", "Waiting for review").await;
    assert!(matches!(reported, Err(SessionError::Internal(_))));
    f.settled().await;
    let placeholder = crate::session_types::placeholder_label(f.id);
    f.live(|handle| {
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        assert_eq!(handle.info.label, placeholder);
        assert_eq!(handle.info.summary, None);
    });
    assert!(f.events().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_yields_to_input_that_arrives_while_it_waits() {
    let f = Fixture::new("sql-idle", "generic", None).await;
    f.application.apply_idle_timeout(f.id, None);
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("idle"));
    f.live(|handle| assert_eq!(handle.info.attention.as_deref(), Some("idle")));
    record_terminal_input(&f.state, f.id, "carry on\r");
    f.settled().await;

    let held = test_worker::pause(&f.store);
    f.application.apply_idle_timeout(f.id, None);
    test_worker::wait_for_internal(&f.store, f.id).await;
    f.live(|handle| handle.runtime.input_generation += 1);
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    f.live(|handle| assert_eq!(handle.info.attention.as_deref(), Some("working")));

    // Output that resumes while it waits also keeps the session working.
    let held = test_worker::pause(&f.store);
    f.application.apply_idle_timeout(f.id, None);
    test_worker::wait_for_internal(&f.store, f.id).await;
    f.live(|handle| handle.runtime.peon_output_revision += 1);
    // A session with a write in progress does not queue another timeout.
    let places = f.places();
    f.application.apply_idle_timeout(f.id, None);
    assert_eq!(f.places(), places);
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reopening_the_same_workspace_keeps_waiting_writes() {
    let f = Fixture::new("sql-reopened", "generic", None).await;
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    record_terminal_input(&f.state, f.id, "describe the release steps\r");
    held.entered().await;
    {
        let mut workspace = f.state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        let root = ws.metadata.root_path();
        ws.metadata = metadata::MetadataStore::with_storage(&root, SessionStorage::ActivatedSql);
        ws.metadata.attach_sql_store(f.store.clone());
    }
    drop(held);
    f.settled().await;
    let label = "describe the release steps";
    assert_eq!(f.record().await.label, label);
    f.live(|handle| {
        assert_eq!(handle.info.label, label);
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authority_withdrawn_during_a_work_write_leaves_no_prompt_status() {
    let f = Fixture::new("sql-revoked-work", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let revoked = async {
        held.entered().await;
        f.application
            .revoke_prompt_authority_for_harness("claude-code")
            .unwrap();
        drop(held);
    };
    let (reported, ()) = tokio::join!(f.prompt("UserPromptSubmit", "native-one"), revoked);
    assert_eq!(reported, Err(SessionError::EmptyBadRequest));
    f.until("cleared status", |saved| saved.attention.is_none())
        .await;
    f.live(|handle| assert_eq!(handle.info.attention, None));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_manual_status_is_saved_shown_and_released() {
    let f = Fixture::new("sql-override", "generic", None).await;
    let choice = Some(ManualAttention::Blocked);
    let set = f.override_with(AttentionOverrideAction::Set, choice, None);
    let expected = SessionAttentionOverride {
        attention: Some("blocked".into()),
        automatic: false,
    };
    assert_eq!(set.await, Ok(expected));
    assert_eq!(f.record().await.attention_source(), "user");
    f.live(|handle| assert_eq!(handle.info.attention.as_deref(), Some("blocked")));
    // Neither input nor the idle timer may replace the user's choice.
    record_terminal_input(&f.state, f.id, "keep going with the plan\r");
    f.application.apply_idle_timeout(f.id, None);
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("blocked"));
    let ended = f.state.sessions.lock().unwrap().remove(f.id).unwrap();
    let absent = f.override_with(AttentionOverrideAction::Set, choice, None);
    assert_eq!(absent.await, Err(NOT_LIVE));
    f.state.sessions.lock().unwrap().insert(f.id.into(), ended);
    let stamp = Some("2026-01-01T00:00:00Z");
    let dismissed = f.override_with(AttentionOverrideAction::DismissPeon, None, stamp);
    assert_eq!(dismissed.await, Err(SessionError::Conflict));
    let released = f.override_with(AttentionOverrideAction::Automatic, None, None);
    assert!(released.await.unwrap().automatic);
    f.live(|handle| assert_eq!(handle.info.attention, None));
    let types: Vec<_> = f.events().iter().map(|e| e["type"].clone()).collect();
    assert_eq!(
        types,
        ["session.attention_override", "session.attention_automatic"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_report_is_saved_shown_and_recorded_once_per_summary() {
    let f = Fixture::new("sql-report", "generic", None).await;
    for _ in 0..2 {
        f.report("blocked", "Waiting for review").await.unwrap();
    }
    let saved = f.record().await;
    assert_eq!(saved.attention.as_deref(), Some("blocked"));
    assert_eq!(saved.summary.as_deref(), Some("Waiting for review"));
    f.live(|handle| {
        assert_eq!(handle.info.attention.as_deref(), Some("blocked"));
        assert_eq!(handle.info.provenance, saved.provenance);
    });
    let events = f.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["summary"], "Waiting for review");
    assert!(events[1].get("summary").is_none_or(|s| s.is_null()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_survives_a_key_that_arrives_while_it_waits() {
    let f = Fixture::new("sql-report-key", "generic", None).await;
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let observed = chrono::Utc::now();
    let signal = |observed_at| AttentionMergeSignal {
        session_id: f.id.into(),
        observed_status: "waiting_for_input".into(),
        message: Some("Which branch?".into()),
        plan_path: metadata::PlanPathUpdate::Unchanged,
        timestamp: iso_now(),
        source: "agent".into(),
        confidence: 1.0,
        observed_at: Some(observed_at),
        hook_receipt_sequence: None,
        reject_stale_observed_at: true,
        update_hook_timestamp: true,
        clear_pending_work_signal: true,
        require_alive: false,
        activate_work_hook: false,
        opencode_authority: None,
        debug_hint_mutation: None,
    };
    let first = signal(observed);
    let waiting = f.blocking(move |app| app.apply_attention_signal(first));
    let typed = async {
        // This guard, this probe and, once submitted, the queued report.
        while Arc::strong_count(&f.store.session_lane(f.id).unwrap()) < 3 {
            tokio::task::yield_now().await;
        }
        record_terminal_input(&f.state, f.id, "\u{1b}[A");
        drop(lane);
    };
    let (reported, ()) = tokio::join!(waiting, typed);
    assert_eq!(reported, Ok(metadata::AttentionMergeResult::Accepted));
    assert_eq!(f.record().await.attention.as_deref(), Some("needs_you"));
    // One observed before that key but received after it is still stale.
    let late = signal(observed + chrono::Duration::microseconds(1));
    let late = f.blocking(move |app| app.apply_attention_signal(late));
    assert_eq!(late.await, Ok(metadata::AttentionMergeResult::Ignored));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn next_prompt_does_not_reuse_a_hook_completion_queued_before_input() {
    let f = Fixture::new("sql-hook-next-prompt", "codex", None).await;
    let ready = || f.live(|handle| crate::next_prompt::begin(handle).is_some());
    let signal = || AttentionMergeSignal {
        session_id: f.id.into(),
        observed_status: "done".into(),
        message: None,
        plan_path: metadata::PlanPathUpdate::Unchanged,
        timestamp: iso_now(),
        source: "codex_hook".into(),
        confidence: 1.0,
        observed_at: Some(chrono::Utc::now()),
        hook_receipt_sequence: None,
        reject_stale_observed_at: true,
        update_hook_timestamp: true,
        clear_pending_work_signal: true,
        require_alive: true,
        activate_work_hook: false,
        opencode_authority: None,
        debug_hint_mutation: None,
    };
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let first = signal();
    let waiting = f.blocking(move |app| app.apply_attention_signal(first));
    let typed = async {
        while Arc::strong_count(&f.store.session_lane(f.id).unwrap()) < 3 {
            tokio::task::yield_now().await;
        }
        f.live(|handle| handle.runtime.next_prompt.input(chrono::Utc::now()));
        drop(lane);
    };
    let (reported, ()) = tokio::join!(waiting, typed);
    assert_eq!(reported, Ok(metadata::AttentionMergeResult::Accepted));
    assert_eq!(f.record().await.attention.as_deref(), Some("idle"));
    assert!(!ready());

    // A new completion can still provide a suggestion.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let next = signal();
    assert_eq!(
        f.blocking(move |app| app.apply_attention_signal(next))
            .await,
        Ok(metadata::AttentionMergeResult::Accepted)
    );
    assert!(ready());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peon_label_needs_a_current_attempt_and_epoch() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-peon-label", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime);
    let label = |text: &'static str, epoch: u64| {
        let view = view.clone();
        f.blocking(move |app| app.persist_input_label(&view, text.into(), epoch, false, false))
    };
    assert!(!label("Stale topic", 1).await);
    let refused = view.clone();
    let refused = f.blocking(move |app| {
        let label = "Withdrawn topic".into();
        app.persist_admitted_input_label(&refused, label, 0, false, false, || false)
    });
    assert!(!refused.await);
    assert_ne!(f.record().await.label, "Withdrawn topic");
    assert!(label("Login redirect", 0).await);
    assert_eq!(f.record().await.label, "Login redirect");
    f.live(|handle| assert_eq!(handle.info.label, "Login redirect"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_opens_is_answered_and_is_revoked() {
    let f = Fixture::new("sql-prompt", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    assert!(registry().is_active(f.id));
    assert_eq!(f.record().await.attention.as_deref(), Some("needs_you"));
    f.live(|handle| {
        assert_eq!(handle.info.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            handle.runtime.active_prompt_kind,
            Some(RuntimePromptKind::Permission)
        );
    });
    let wrong = f.prompt("Notification", "native-two").await;
    assert_eq!(wrong, Err(SessionError::EmptyBadRequest));
    record_terminal_input(&f.state, f.id, "\r");
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    f.live(|handle| assert_eq!(handle.runtime.active_prompt_kind, None));

    f.prompt("Notification", "native-one").await.unwrap();
    f.application
        .revoke_prompt_authority_for_harness("claude-code")
        .unwrap();
    assert!(!registry().is_active(f.id));
    f.settled().await;
    assert_eq!(f.record().await.attention, None);
    f.live(|handle| {
        assert_eq!(handle.info.attention, None);
        assert_eq!(handle.runtime.active_prompt_kind, None);
    });
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_one_key_answer_counts_even_before_its_prompt_is_shown() {
    let f = Fixture::new("sql-early-answer", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let answered = async {
        held.entered().await;
        f.live(|handle| assert_eq!(handle.info.attention, None));
        record_terminal_input(&f.state, f.id, "1");
        drop(held);
    };
    let (opened, ()) = tokio::join!(f.prompt("Notification", "native-one"), answered);
    opened.unwrap();
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    f.live(|handle| {
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        assert_eq!(handle.runtime.active_prompt_kind, None);
        assert_eq!(handle.runtime.committed_input_sequence, 0);
        // A repeat of the answered prompt, observed before the key, is stale.
        let answered = handle.runtime.answered_in_lane_at.unwrap();
        let earlier = Some(answered - chrono::Duration::milliseconds(1));
        assert!(prompt_stale(handle, earlier, 9, Some(answered)));
    });
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_prompt_is_cleared_once_the_store_recovers() {
    let f = Fixture::new("sql-revoke-retry", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    let held = test_worker::pause(&f.store);
    f.application
        .revoke_prompt_authority_for_harness("claude-code")
        .unwrap();
    // Past the store's own deadline, so the first attempt must fail.
    tokio::time::sleep(Duration::from_millis(2_200)).await;
    f.live(|handle| assert_eq!(handle.info.attention.as_deref(), Some("needs_you")));
    drop(held);
    f.until("cleared prompt", |saved| saved.attention.is_none())
        .await;
    f.live(|handle| assert_eq!(handle.info.attention, None));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_prompt_clear_spares_a_newer_alert_but_not_an_unanswered_prompt() {
    for newer in [false, true] {
        let id = ["sql-clear-kept", "sql-clear-newer"][usize::from(newer)];
        let f = Fixture::new(id, "claude-code", Some("native-one")).await;
        authorise(f.id, "native-one");
        f.prompt("Notification", "native-one").await.unwrap();
        let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
        f.application
            .revoke_prompt_authority_for_harness("claude-code")
            .unwrap();
        f.live(|handle| {
            // Input that writes nothing does not answer the prompt.
            handle.runtime.committed_input_sequence += 1;
            if newer {
                handle.runtime.attention_owner.accepted_write();
            }
        });
        drop(lane);
        f.settled().await;
        let expected = newer.then_some("needs_you");
        assert_eq!(f.record().await.attention.as_deref(), expected);
        withdraw_authority(f.id);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_typed_before_its_prompt_is_shown_keeps_the_summary() {
    let f = Fixture::new("sql-summary-kept", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.report_summary("Refactoring the login flow").await;
    let seen = f.live(|handle| SeenSummary::from_live(&handle.info));
    assert!(seen.is_some());
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let answered = async {
        held.entered().await;
        record_terminal_input(&f.state, f.id, "yes go ahead with that edit\r");
        // The path that captures the summary runs before delivery.
        let writes = f.application.sql_writes().unwrap();
        let topic = InputTopic {
            line: "yes go ahead with that edit".into(),
            label_line: "yes go ahead with that edit".into(),
            label_worthy: true,
            summary: seen,
            epoch: 0,
        };
        f.application
            .record_user_input_topic_sql(writes, f.id, topic);
        drop(held);
    };
    let (opened, ()) = tokio::join!(f.prompt("Notification", "native-one"), answered);
    opened.unwrap();
    f.settled().await;
    let saved = f.record().await;
    assert_eq!(saved.attention.as_deref(), Some("working"));
    assert_eq!(saved.summary.as_deref(), Some("Refactoring the login flow"));

    // An ordinary line does retire it, in the record and on screen.
    record_terminal_input(&f.state, f.id, "\r");
    let topic = InputTopic {
        line: "now write the release notes".into(),
        label_line: "now write the release notes".into(),
        label_worthy: true,
        summary: f.live(|handle| SeenSummary::from_live(&handle.info)),
        epoch: 0,
    };
    let writes = f.application.sql_writes().unwrap();
    f.application
        .record_user_input_topic_sql(writes, f.id, topic);
    f.settled().await;
    assert_eq!(f.record().await.summary, None);
    f.live(|handle| assert_eq!(handle.info.summary, None));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_that_answers_a_hook_approval_keeps_the_summary() {
    let f = Fixture::new("sql-approval-summary", "opencode", None).await;
    f.live(|handle| {
        handle.active_work_hook = true;
        handle.info.attention = Some("needs_you".into());
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.runtime.active_prompt_kind = Some(RuntimePromptKind::Permission);
        assert!(!can_clear_input_summary(handle));
    });
    record_terminal_input(&f.state, f.id, "yes go ahead with that edit\r");
    let answer = f.live(|handle| handle.runtime.input_generation);
    f.settled().await;
    // Leaving the window sends a focus report, which is no answer.
    record_terminal_input(&f.state, f.id, "\u{1b}[O");
    // The approval may be gone before the line's own write is built.
    f.live(|handle| {
        handle.runtime.active_prompt_kind = None;
        handle.active_work_hook = false;
        assert!(handle.runtime.input_generation > answer);
        assert!(!input_clears_summary(handle, answer));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_the_store_refused_still_ends_older_prompts() {
    let f = Fixture::new("sql-answer-refused", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    let held = test_worker::pause(&f.store);
    f.application.reset_session_topic(f.id, None);
    test_worker::wait_for_internal(&f.store, f.id).await;
    record_terminal_input(&f.state, f.id, "y");
    let answered_at = f.live(|handle| handle.runtime.accepted_input_at);
    f.live(|handle| assert!(handle.runtime.committed_input_at < answered_at));
    // Long enough for the write ahead and then this one to be given up.
    tokio::time::sleep(Duration::from_millis(5300)).await;
    f.live(|handle| assert_eq!(handle.runtime.committed_input_at, answered_at));
    drop(held);
    f.settled().await;
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_reported_while_an_answer_is_saved_survives() {
    let f = Fixture::new("sql-approval-newer", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    for newer in [false, true] {
        f.prompt("Notification", "native-one").await.unwrap();
        f.live(|handle| {
            let generation = handle.runtime.run_generation();
            handle.runtime.native_approval = Some(NativeApprovalState::new(generation));
        });
        let mut held = test_worker::hold_next_internal(&f.store, f.id);
        record_terminal_input(&f.state, f.id, "y");
        held.entered().await;
        let revision = f.live(|handle| {
            let tracker = handle.runtime.native_approval.as_mut().unwrap();
            if newer {
                tracker.invalidate();
            }
            tracker.hook_revision()
        });
        drop(held);
        f.settled().await;
        let after = f.live(|handle| handle.runtime.native_approval.as_ref()?.hook_revision());
        assert_eq!(after == revision, newer);
    }
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_typed_right_after_an_answer_retires_the_summary() {
    let f = Fixture::new("sql-summary-retired", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.report_summary("Refactoring the login flow").await;
    f.prompt("Notification", "native-one").await.unwrap();
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    record_terminal_input(&f.state, f.id, "y");
    held.entered().await;
    // The prompt still shows, because its answer is not saved yet.
    f.live(|handle| assert!(!can_clear_input_summary(handle)));
    let outcome = mark_committed_input_working_with_outcome(
        &f.state,
        f.id,
        CommittedInput {
            output_boundary: None,
            line_completed: true,
            printable_keystroke: true,
            mouse_button_event: false,
        },
    );
    assert!(outcome.can_clear_summary);
    let topic = InputTopic {
        line: "now write the release notes".into(),
        label_line: "now write the release notes".into(),
        label_worthy: true,
        summary: f.live(|handle| SeenSummary::from_live(&handle.info)),
        epoch: 0,
    };
    let writes = f.application.sql_writes().unwrap();
    f.application
        .record_user_input_topic_sql(writes, f.id, topic);
    drop(held);
    f.settled().await;
    assert_eq!(f.record().await.summary, None);
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_spares_newer_attention_and_survives_a_revocation() {
    for revoked in [false, true] {
        let id = ["sql-reset-newer", "sql-reset-revoked"][usize::from(revoked)];
        let f = Fixture::new(id, "claude-code", Some("native-one")).await;
        authorise(f.id, "native-one");
        f.prompt("Notification", "native-one").await.unwrap();
        assert!(f.application.prepare_prompt_identity_reset(f.id, "/clear"));
        let mut held = test_worker::hold_next_internal(&f.store, f.id);
        f.application.commit_prompt_identity_reset_after_input(f.id);
        held.entered().await;
        if revoked {
            f.application
                .revoke_prompt_authority_for_harness("claude-code")
                .unwrap();
        } else {
            record_terminal_input(&f.state, f.id, "start on the next task\r");
        }
        drop(held);
        let expected = (!revoked).then_some("working");
        f.until("settled reset", |saved| {
            saved.attention.as_deref() == expected
        })
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        f.settled().await;
        assert_eq!(f.record().await.attention.as_deref(), expected);
        withdraw_authority(f.id);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabling_a_tool_during_a_reset_spares_newer_attention() {
    let f = Fixture::new("sql-revoke-spares", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    assert!(f.application.prepare_prompt_identity_reset(f.id, "/clear"));
    // The reset noted the prompt, then a new line replaced it.
    f.live(|handle| {
        registry().note_reset_attention(f.id, handle.runtime.attention_owner.snapshot());
    });
    record_terminal_input(&f.state, f.id, "start on the next task\r");
    f.settled().await;
    registry().deactivate_for_reset(f.id);
    f.application
        .revoke_prompt_authority_for_harness("claude-code")
        .unwrap();
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    f.live(|handle| assert_eq!(handle.info.attention.as_deref(), Some("working")));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabling_a_tool_spares_attention_that_no_prompt_set() {
    let f = Fixture::new("sql-revoke-unprompted", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    record_terminal_input(&f.state, f.id, "start on the next task\r");
    f.settled().await;
    assert!(f.application.prepare_prompt_identity_reset(f.id, "/clear"));
    f.application
        .revoke_prompt_authority_for_harness("claude-code")
        .unwrap();
    f.settled().await;
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_during_a_prompt_write_keeps_the_old_prompt_hidden() {
    let f = Fixture::new("sql-reset-prompt", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let reset = async {
        held.entered().await;
        assert!(f.application.prepare_prompt_identity_reset(f.id, "/clear"));
        drop(held);
    };
    let (opened, ()) = tokio::join!(f.prompt("Notification", "native-one"), reset);
    assert_eq!(opened, Err(SessionError::EmptyBadRequest));
    assert!(!registry().is_active(f.id));
    f.until("cleared prompt", |saved| saved.attention.is_none())
        .await;
    f.live(|handle| assert_ne!(handle.info.attention.as_deref(), Some("needs_you")));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_too_long_for_a_guard_is_a_retryable_failure() {
    let f = Fixture::new("sql-guard-timeout", "generic", None).await;
    let writes = f.application.sql_writes().unwrap();
    let runtime = f.application.live_runtime(f.id).unwrap();
    let state = f.state.clone();
    let (held, holding) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _transition = state.prompt_transition_lock.lock().unwrap();
        held.send(()).unwrap();
        let _ = released.recv();
    });
    holding.recv().unwrap();
    let outcome = writes.submit(f.id, runtime, |_| Step::Done(())).finish();
    let outcome = outcome.await;
    release.send(()).unwrap();
    holder.join().unwrap();
    assert!(matches!(
        outcome,
        Err(WriteFailure::Store(StoreError::Expired))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_reset_retires_its_identity_and_then_shows_the_queued_prompt() {
    let f = Fixture::new("sql-reset", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.prompt("Notification", "native-one").await.unwrap();
    assert!(f.application.prepare_prompt_identity_reset(f.id, "/clear"));
    f.application.commit_prompt_identity_reset_after_input(f.id);
    assert!(!registry().is_active(f.id));
    f.until("retired identity and prompt", |saved| {
        saved.attention.is_none()
            && saved
                .resume
                .as_ref()
                .is_some_and(|resume| resume.harness_session_id.is_none())
    })
    .await;
    f.live(|handle| {
        assert_eq!(native_id(handle), None);
        assert_eq!(handle.info.attention, None);
    });

    // The new conversation and its first prompt arrive before its identity is
    // saved. Nothing may be shown until that owner publishes the identity.
    assert_eq!(
        registry().register_native_id(f.id, "claude-code", GENERATION, "native-two", true, None,),
        crate::runtime::prompt_authority::BindResult::Held
    );
    let queued = f.prompt("Notification", "native-two").await;
    assert_eq!(queued, Err(SessionError::Accepted));
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    f.application.commit_prompt_identity_reset(f.id);
    held.entered().await;
    assert!(!registry().is_active(f.id));
    f.live(|handle| {
        assert_eq!(native_id(handle), None);
        assert_eq!(handle.info.attention, None);
    });
    drop(held);
    f.until("queued prompt", |saved| {
        saved.attention.as_deref() == Some("needs_you")
    })
    .await;
    let resume = f.record().await.resume.unwrap();
    assert_eq!(resume.harness_session_id.as_deref(), Some("native-two"));
    let captured = f.events();
    let captured = captured
        .iter()
        .filter(|event| event["type"] == "session.harness_session_captured");
    assert_eq!(captured.count(), 1);
    assert!(registry().is_active(f.id));
    assert!(!registry().identity_reset_pending(f.id));
    f.live(|handle| {
        assert_eq!(native_id(handle), Some("native-two"));
        assert_eq!(handle.info.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            handle.runtime.active_prompt_kind,
            Some(RuntimePromptKind::Permission)
        );
    });
    withdraw_authority(f.id);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_sql_submission_cannot_borrow_input_while_queued() {
    use crate::runtime::prompt_authority::{ClaudeJobs, ClaudePrompt, TaskPresence};
    let f = Fixture::new("sql-claude-prompt-order", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    let first = ClaudePrompt::fixture(1);
    let second = ClaudePrompt::fixture(2);
    let empty = |prompt| {
        let input = f.live(|h| h.runtime.committed_input_sequence);
        registry()
            .observe_claude_jobs(
                f.id,
                GENERATION,
                "native-one",
                ClaudeJobs::Stop {
                    tasks: TaskPresence::Empty,
                },
                prompt,
                (input, 0),
            )
            .unwrap()
            .completion
            .unwrap()
            .has_empty_parent()
    };
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let delayed = async {
        held.entered().await;
        let seq = f.live(|h| h.runtime.hook_receipt_sequence);
        let later = async {
            tokio::time::timeout(Duration::from_secs(4), async {
                while f.live(|h| h.runtime.hook_receipt_sequence) == seq {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            f.live(|h| h.runtime.committed_input_sequence += 1);
            drop(held);
        };
        let (result, ()) = tokio::join!(
            f.prompt_with_digest("UserPromptSubmit", "native-one", first),
            later
        );
        result.unwrap();
    };
    let (opened, ()) = tokio::join!(f.prompt("Notification", "native-one"), delayed);
    opened.unwrap();
    f.settled().await;
    assert!(!empty(first));
    f.prompt_with_digest("UserPromptSubmit", "native-one", second)
        .await
        .unwrap();
    assert!(!empty(first));
    assert!(empty(second));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_native_policy_publishes_before_first_prompt_and_preserves_waits() {
    let f = Fixture::new("native-claude-policy", "claude-code", Some("native-one")).await;
    authorise(f.id, "native-one");
    f.live(|h| {
        h.runtime.claude_native = true;
        h.runtime.committed_input_sequence = 1;
        assert!(matches!(
            crate::session_application::sql_runtime::peon_policy(f.id, h),
            PeonPolicy::PreserveAttention
        ));
    });
    f.prompt_with_digest(
        "UserPromptSubmit",
        "native-one",
        crate::runtime::prompt_authority::ClaudePrompt::fixture(1),
    )
    .await
    .unwrap();
    assert_eq!(f.record().await.attention.as_deref(), Some("working"));
    let send = |status| {
        let runtime = f.live(|h| h.runtime.identity());
        let id = f.id;
        f.blocking(move |app| app.publish_claude(id, runtime, status, |_| true))
    };
    send(PromptStatus::Unknown).await;
    assert_eq!(f.record().await.attention.as_deref(), Some("unknown"));
    assert_eq!(
        f.live(|h| h.info.attention.clone()).as_deref(),
        Some("unknown")
    );
    send(PromptStatus::Idle).await;
    assert_eq!(f.record().await.attention.as_deref(), Some("idle"));
    f.prompt_with_digest(
        "UserPromptSubmit",
        "native-one",
        crate::runtime::prompt_authority::ClaudePrompt::fixture(1),
    )
    .await
    .unwrap();
    assert_eq!(
        f.record().await.attention.as_deref(),
        Some("idle"),
        "duplicate submit"
    );
    f.prompt("Notification", "native-one").await.unwrap();
    send(PromptStatus::Idle).await;
    assert_eq!(f.record().await.attention.as_deref(), Some("needs_you"));
    withdraw_authority(f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_native_return_and_revocation_before_notification() {
    let f = Fixture::new("claude-native-revoke", "claude-code", Some("native-one")).await;
    let id = f.id;
    authorise(id, "native-one");
    let runtime = f.live(|h| {
        h.runtime.claude_native = true;
        h.runtime.identity()
    });
    f.blocking(move |app| app.publish_claude(id, runtime, PromptStatus::Idle, |_| true))
        .await;
    let before = f.live(|h| h.runtime.committed_input_sequence);
    record_terminal_input(&f.state, id, "\r");
    f.settled().await;
    assert_eq!(f.live(|h| h.runtime.committed_input_sequence), before + 1);
    let after_return = f.record().await.attention;
    record_terminal_input(&f.state, id, "next\r");
    f.settled().await;
    f.prompt_with_digest(
        "UserPromptSubmit",
        "native-one",
        crate::runtime::prompt_authority::ClaudePrompt::fixture(2),
    )
    .await
    .unwrap();
    assert_eq!(f.record().await.attention.as_deref(), Some("unknown"));
    f.application
        .revoke_prompt_authority_for_harness("claude-code")
        .unwrap();
    f.settled().await;
    assert_eq!(
        (after_return, f.record().await.attention),
        (Some("idle".into()), None)
    );
    withdraw_authority(id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn claude_native_revocation_during_idle_save_withdraws_native_status() {
    let f = Fixture::new(
        "native-revoke-during-idle",
        "claude-code",
        Some("native-one"),
    )
    .await;
    let id = f.id;
    authorise(id, "native-one");
    let runtime = f.live(|h| {
        h.runtime.claude_native = true;
        h.runtime.identity()
    });
    let send = |status| {
        let run = runtime.clone();
        f.blocking(move |app| app.publish_claude(id, run, status, |_| true))
    };
    send(PromptStatus::Work).await;
    let mut held = test_worker::hold_next_internal(&f.store, id);
    let revoke = async {
        held.entered().await;
        f.application
            .revoke_prompt_authority_for_harness("claude-code")
            .unwrap();
        drop(held);
    };
    tokio::join!(send(PromptStatus::Idle), revoke);
    f.settled().await;
    assert_eq!(f.record().await.attention, None);
    assert_eq!(f.live(|h| h.info.attention.clone()), None);
    withdraw_authority(id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_pre_invocation_sql_recheck_does_not_skip_quota_warning_arriving_mid_write() {
    let f = Fixture::new("sql-agy-recheck-once", "antigravity", None).await;
    let initial_banner = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\n";
    let latched_at = chrono::Utc::now() - chrono::Duration::seconds(5);
    f.live(|h| {
        h.runtime.terminal_status_profile =
            Some(crate::runtime::terminal_status::Profile::Antigravity);
        h.runtime.terminal_status_active = false;
        h.output_buffer.push(initial_banner.trim().to_string());
        h.scan_buf.push_str(initial_banner);
        h.capacity.record_output(1, initial_banner.len() as u64);
        h.capacity.at_usage_limit_latched = true;
        h.capacity.session_only_latch = true;
        h.runtime.usage_limit_latched_at = Some(latched_at);
    });
    let expected_origin = f.live(|h| (h.capacity.output_lines_seen, h.capacity.scan_bytes_seen));

    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let pre_invocation = AttentionMergeSignal {
        session_id: f.id.into(),
        observed_status: "working".into(),
        message: None,
        plan_path: metadata::PlanPathUpdate::Unchanged,
        timestamp: iso_now(),
        source: "antigravity_hook".into(),
        confidence: 1.0,
        observed_at: Some(chrono::Utc::now()),
        hook_receipt_sequence: None,
        reject_stale_observed_at: true,
        update_hook_timestamp: true,
        clear_pending_work_signal: true,
        require_alive: true,
        activate_work_hook: true,
        opencode_authority: None,
        debug_hint_mutation: None,
    };
    let apply = f.blocking(move |app| app.apply_attention_signal(pre_invocation));
    let mid_write_warning = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h.\n";
    let inject_warning = async {
        // Planning has already run and admitted this PreInvocation; pause
        // during the SQLite write before `Write::recheck` executes.
        held.entered().await;
        f.live(|h| {
            h.output_buffer.push(mid_write_warning.trim().to_string());
            h.scan_buf.push_str(mid_write_warning);
            h.capacity.record_output(1, mid_write_warning.len() as u64);
        });
        drop(held);
    };
    let (reported, ()) = tokio::join!(apply, inject_warning);
    assert_eq!(reported, Ok(metadata::AttentionMergeResult::Accepted));

    assert_eq!(
        f.live(|h| h.capacity.resume_scan_origin),
        Some(expected_origin),
        "SQL Write::recheck must not advance the PreInvocation boundary past output that arrived mid-write"
    );

    // Clean output after the mid-write quota warning must not clear Capped.
    let clean = "Working on response...\n";
    f.live(|h| {
        h.output_buffer.push(clean.trim().to_string());
        h.scan_buf.push_str(clean);
        h.capacity.record_output(1, clean.len() as u64);
    });
    let state = f.state.clone();
    let infos = f
        .blocking(move |_| crate::session_projection::SessionProjection::new(state).list())
        .await
        .unwrap();
    let info = infos.iter().find(|s| s.id == f.id).unwrap();
    assert_eq!(
        info.at_usage_limit,
        Some(true),
        "quota warning arriving during SQL write must keep Capped latched"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn claude_native_revoked_notification_cannot_survive_automatic_release() {
    let f = Fixture::new(
        "native-revoke-notification",
        "claude-code",
        Some("native-one"),
    )
    .await;
    authorise(f.id, "native-one");
    f.live(|h| h.runtime.claude_native = true);
    f.override_with(
        AttentionOverrideAction::Set,
        Some(ManualAttention::Blocked),
        None,
    )
    .await
    .unwrap();
    f.override_with(AttentionOverrideAction::Automatic, None, None)
        .await
        .unwrap();
    assert_eq!(f.record().await.attention, None);
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let revoke = async {
        held.entered().await;
        f.application
            .revoke_prompt_authority_for_harness("claude-code")
            .unwrap();
        drop(held);
    };
    let (result, ()) = tokio::join!(f.prompt("Notification", "native-one"), revoke);
    assert!(result.is_err());
    f.settled().await;
    assert_eq!(f.record().await.attention, None);
    assert_eq!(f.live(|h| h.info.attention.clone()), None);
    withdraw_authority(f.id);
}
