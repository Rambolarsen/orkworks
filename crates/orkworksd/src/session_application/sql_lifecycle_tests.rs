//! Starting, ending and resuming sessions against an activated SQL workspace,
//! where every JSON record access refuses. The Unix cases run a real process.
use super::super::tests::git_creation_request;
use super::*;
use crate::session_application::sql_attention::tests::{Fixture, CREATED};
use crate::session_store::test_worker;

/// A session whose tool has exited, as the previous run would leave it.
async fn ended(id: &'static str) -> Fixture {
    let f = Fixture::new(id, "opencode", Some("native-1")).await;
    f.report_summary("Earlier work").await;
    assert!(f.stop(TerminalStatus::Ended).await);
    f.settle().await;
    let saved = f.record().await;
    assert_eq!(
        (saved.lifecycle.as_str(), saved.lifecycle_phase.as_str()),
        ("dead", "ended")
    );
    f
}

impl Fixture {
    fn run(&self) -> RuntimeGeneration {
        self.live(|handle| handle.runtime.run_generation())
    }

    fn phase(&self) -> String {
        self.live(|handle| handle.info.lifecycle_phase.clone())
    }

    async fn stop(&self, status: TerminalStatus) -> bool {
        let status = TransitionStatus::Terminal(status);
        self.application
            .change_status(self.id, Some(self.run()), status, None)
            .await
            .unwrap()
    }

    async fn settle(&self) {
        let writes = self.application.sql_writes().unwrap();
        let generation = self.run();
        self.application
            .settle_ending_sql(writes, self.id, generation, "ended")
            .await;
    }

    async fn plan(&self) -> (SavedSession, PreparedResumeLaunch, SessionHandle) {
        let saved = saved_for_resume(&self.state, self.id)
            .await
            .unwrap()
            .unwrap();
        let registry = self.state.harness_catalog.read().unwrap().clone();
        let strategy = Some(harness::ResumeStrategy::Exact);
        let ResumePreparation::Ready { prepared, .. } =
            plan_resume_preparation(&self.state, &registry, self.id, strategy, Some(&saved))
                .unwrap()
        else {
            panic!("no native probe expected");
        };
        let memory = prepared.meta.resume.clone();
        let info = build_resumed_session_info(self.id, "now", &registry, &prepared, &memory);
        let (handle, _) = super::super::sql_attention::tests::live_handle(info);
        (saved, *prepared, handle)
    }

    async fn admit(&self) -> Result<ResumeAdmission, SessionError> {
        let (saved, prepared, handle) = self.plan().await;
        let generation = Some(self.run());
        admit_resume(&self.state, &saved, "now", &prepared, handle, generation).await
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = std::time::Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < limit, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_session_is_saved_before_it_starts_and_its_failed_start_ends_it() {
    let f = Fixture::new("sql-create-host", "codex", None).await;
    let request = git_creation_request(&f.state);
    let info = f.application.create_session(request).await.unwrap();
    assert_eq!(info.status, "creating");
    let id = info.id.clone();
    let stored = f.store.get(id.clone()).await.unwrap();
    assert!(stored.is_some(), "the record exists before the response");
    let state = f.state.clone();
    until("the failed start ends the session", || {
        state.sessions.lock().unwrap()[&id].info.lifecycle_phase == "ended"
    })
    .await;
    let stored = f.store.get(info.id.clone()).await.unwrap().unwrap();
    let stored: metadata::SessionMetadata = serde_json::from_value(stored).unwrap();
    assert_eq!(stored.status, "error");
    assert_eq!(stored.lifecycle_phase, "ended");
    assert_eq!(stored.label, info.label);
    let shown = state.sessions.lock().unwrap()[&info.id].info.clone();
    assert!(shown.startup_failure.is_some());
    assert_eq!(stored.startup_failure, shown.startup_failure);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_that_cannot_be_saved_never_starts() {
    let f = Fixture::new("sql-create-refused", "codex", None).await;
    let request = git_creation_request(&f.state);
    let held = test_worker::pause(&f.store);
    let refused = f.application.create_session(request).await;
    assert!(matches!(refused, Err(SessionError::Internal(_))));
    assert_eq!(f.state.sessions.lock().unwrap().len(), 1);
    drop(held);
    let counts = f.store.exists(vec![f.id.into()]).await;
    assert!(counts.is_ok(), "the store goes on");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_and_its_worktree_are_saved_together() {
    let f = Fixture::new("sql-worktree", "codex", None).await;
    let writes = f.application.sql_writes().unwrap();
    let worktree = crate::session_archive::ManagedWorktreeRecord {
        root: "/tmp/worktree".into(),
        common_dir: "/tmp/repo/.git".into(),
        branch: "orkworks/test".into(),
        base_ref: "main".into(),
        managed_hook_files: vec![],
        hook_note: None,
        cleanup_status: crate::session_archive::ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
    };
    let mut record = f.record().await;
    record.id = "sql-worktree-owner".into();
    let pending = |record: &metadata::SessionMetadata| {
        let begin =
            |ws: &WorkspaceState| PendingCreation::begin(writes.clone(), ws, record.clone());
        writes.with_workspace(begin).unwrap().unwrap()
    };
    pending(&record).save(Some(worktree.clone())).await.unwrap();
    let saved = writes
        .organization(&record.id, CREATED, false)
        .await
        .unwrap();
    assert_eq!(saved.managed_worktree_custody.as_ref(), Some(&worktree));

    let removed = crate::session_archive::ManagedWorktreeCleanupStatus::Removed;
    let note = Some("start failed".to_owned());
    let recorded = writes.record_worktree_cleanup(&record.id, CREATED, removed.clone(), note);
    recorded.await.unwrap();
    let saved = writes
        .organization(&record.id, CREATED, false)
        .await
        .unwrap();
    let saved = saved.managed_worktree_custody.unwrap();
    assert_eq!(saved.cleanup_status, removed);

    // A worktree the store refuses leaves no session behind either.
    record.id = "sql-worktree-refused".into();
    let mut refused = worktree;
    refused.root = String::new();
    assert!(pending(&record).save(Some(refused)).await.is_err());
    assert_eq!(f.store.get(record.id).await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_accepted_during_the_start_is_saved() {
    let f = Fixture::new("sql-start-line", "codex", None).await;
    f.live(|handle| handle.info.lifecycle = "creating".into());
    let runtime = f.live(|handle| handle.runtime.identity());
    let writes = f.application.sql_writes().unwrap();
    let saved = writes.submit(f.id, runtime, |_| Step::Done(true)).finish();
    assert!(saved.await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_waits_for_earlier_lines_but_not_for_a_stalled_store() {
    let f = Fixture::new("sql-end-order", "codex", None).await;
    let held = test_worker::pause(&f.store);
    let runtime = f.live(|handle| handle.runtime.identity());
    let writes = f.application.sql_writes().unwrap();
    let line = writes.submit(f.id, runtime, |view| {
        Step::Done(view.handle.info.lifecycle_phase.clone())
    });
    let started = std::time::Instant::now();
    assert!(f.stop(TerminalStatus::Ended).await);
    assert!(started.elapsed() < EXIT_GRACE);
    assert_eq!(f.phase(), "ending");
    assert_eq!(line.finish().await.unwrap(), "active");
    drop(held);
    f.settle().await;
    assert_eq!(f.phase(), "ended");
    let saved = f.record().await;
    assert_eq!(
        (saved.status.as_str(), saved.lifecycle_phase.as_str()),
        ("ended", "ended")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_the_store_refused_at_first_is_saved_later() {
    let f = Fixture::new("sql-end-retry", "codex", None).await;
    let held = test_worker::pause(&f.store);
    assert!(f.stop(TerminalStatus::Ended).await);
    let application = SessionApplication::new(f.state.clone());
    let (writes, id, generation) = (application.sql_writes().unwrap(), f.id, f.run());
    let settling = tokio::spawn(async move {
        application
            .settle_ending_sql(writes, id, generation, "ended")
            .await;
    });
    // Longer than one save may take.
    tokio::time::sleep(Duration::from_millis(2600)).await;
    assert_eq!(f.phase(), "ending");
    drop(held);
    tokio::time::timeout(Duration::from_secs(20), settling)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(f.phase(), "ended");
    assert_eq!(f.record().await.lifecycle_phase, "ended");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exit_without_a_status_still_ends_the_session() {
    let f = Fixture::new("sql-end-bare", "codex", None).await;
    // As the exit path does when the status change did not come in time.
    f.live(|handle| crate::runtime::observed_status::mark_handle_ending(handle, iso_now()));
    tokio::time::timeout(Duration::from_secs(20), f.settle())
        .await
        .unwrap();
    assert_eq!(f.phase(), "ended");
    let saved = f.record().await;
    let saved = (saved.status.as_str(), saved.lifecycle_phase.as_str());
    assert_eq!(saved, ("ended", "ended"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_end_never_reaches_the_resumed_run() {
    let f = Fixture::new("sql-end-replaced", "opencode", Some("native-1")).await;
    let held = test_worker::pause(&f.store);
    assert!(f.stop(TerminalStatus::Error).await);
    // The first save expires. The replacement appears before the next one.
    let info = f.live(|handle| handle.info.clone());
    let (mut next, _commands) = super::super::sql_attention::tests::live_handle(info);
    next.info.lifecycle = "alive".into();
    next.info.lifecycle_phase = "active".into();
    let writes = f.application.sql_writes().unwrap();
    let turn = tokio::time::timeout(Duration::from_secs(5), writes.turn(f.id)).await;
    drop(turn.unwrap());
    f.live(|handle| *handle = next);
    drop(held);
    let before = f.revision().await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!((f.phase().as_str(), f.revision().await), ("active", before));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_for_a_replaced_runtime_changes_nothing() {
    let f = Fixture::new("sql-stale-status", "codex", None).await;
    let before = f.revision().await;
    let status = TransitionStatus::Terminal(TerminalStatus::Ended);
    let stale = f.run() + 1;
    let changed = f
        .application
        .change_status(f.id, Some(stale), status, None)
        .await
        .unwrap();
    assert!(!changed);
    f.settled().await;
    assert_eq!((f.phase().as_str(), f.revision().await), ("active", before));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_is_saved_and_keeps_the_source_of_its_summary() {
    let f = ended("sql-resume").await;
    let admission = f.admit().await.unwrap();
    let saved = f.record().await;
    assert_eq!(
        (saved.status.as_str(), saved.lifecycle.as_str()),
        ("creating", "creating")
    );
    assert_eq!(saved.summary.as_deref(), Some("Earlier work"));
    f.live(|handle| {
        assert_eq!(handle.info.summary.as_deref(), Some("Earlier work"));
        assert_eq!(
            handle.info.provenance.summary_source,
            saved.provenance.summary_source
        );
        assert!(handle.info.provenance.summary_source.is_some());
    });
    admission.commit();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_that_cannot_be_saved_puts_the_ended_session_back() {
    let f = ended("sql-resume-refused").await;
    let (saved, prepared, handle) = f.plan().await;
    let (before, generation) = (f.revision().await, f.run());
    // The store stalls between the last read and the save.
    let mut read = test_worker::hold_next_effective_organization(&f.store, f.id);
    let state = f.state.clone();
    let admission = tokio::spawn(async move {
        admit_resume(&state, &saved, "now", &prepared, handle, Some(generation))
            .await
            .map(drop)
    });
    read.entered().await;
    let stalled = test_worker::queue_pause(&f.store);
    let state = f.state.clone();
    let held = tokio::task::spawn_blocking(move || {
        // A queued save overtakes the stall, so nothing may reach the save
        // before the stall holds the store: installing the new run needs this.
        let _sessions = state.sessions.lock().unwrap();
        drop(read);
        stalled()
    });
    let held = held.await.unwrap();
    until("the new run is installed", || f.run() != generation).await;
    let refused = admission.await.unwrap();
    assert!(
        matches!(refused, Err(SessionError::Internal(_))),
        "{refused:?}"
    );
    drop(held);
    assert_eq!((f.run(), f.phase().as_str()), (generation, "ended"));
    assert_eq!(f.revision().await, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_planned_from_an_older_record_is_refused() {
    let f = ended("sql-resume-stale").await;
    let (saved, mut prepared, handle) = f.plan().await;
    prepared.meta.cwd.push_str("/elsewhere");
    let (before, generation) = (f.revision().await, f.run());
    let refused = admit_resume(&f.state, &saved, "now", &prepared, handle, Some(generation));
    assert!(matches!(
        refused.await.map(drop),
        Err(SessionError::ConflictWithMessage(_))
    ));
    assert_eq!((f.run(), f.revision().await), (generation, before));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_waits_for_no_other_action_on_the_session() {
    let f = ended("sql-resume-reserved").await;
    let (saved, prepared, handle) = f.plan().await;
    let organization = {
        let workspace = f.state.workspace.lock().unwrap();
        workspace.as_ref().unwrap().metadata.organization.clone()
    };
    let _archive = organization.reserve(f.id).unwrap();
    let generation = Some(f.run());
    let refused = admit_resume(&f.state, &saved, "now", &prepared, handle, generation).await;
    assert!(matches!(
        refused.map(drop),
        Err(SessionError::ConflictWithMessage(_))
    ));
    assert_eq!(f.record().await.lifecycle_phase, "ended");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_real_session_starts_ends_and_resumes_while_the_store_stalls() {
    use crate::runtime::terminal_runtime::record_terminal_input;
    let f = Fixture::new("sql-real-host", "codex", None).await;
    let mut request = git_creation_request(&f.state);
    let script = "read line; printf %s \"$line\" > received";
    f.state
        .harness_store
        .mutate(&f.state.harness_catalog, |document| {
            let tool = document.overrides.entry("opencode".into()).or_default();
            tool.launch = Some(harness::definition::LaunchPatch {
                command: Some("/bin/sh".into()),
                args: Some(vec!["-c".into(), script.into()]),
                ..Default::default()
            });
            tool.resume = Some(Some(harness::definition::ResumePatch {
                latest_cwd: Some(Some(harness::CommandTemplate {
                    command: "/bin/sh".into(),
                    args: vec!["-c".into(), "exit 0".into()],
                })),
                ..Default::default()
            }));
            Ok(())
        })
        .unwrap();
    request.initial_prompt = None;
    let id = f.application.create_session(request).await.unwrap().id;
    let state = f.state.clone();
    let phase = || {
        state.sessions.lock().unwrap()[&id]
            .info
            .lifecycle_phase
            .clone()
    };
    until("the process runs", || phase() == "active").await;

    // Bytes reach the process while the store is stalled, and so does its exit.
    let held = test_worker::pause(&f.store);
    let control = state.sessions.lock().unwrap()[&id]
        .runtime
        .control_tx
        .clone();
    let line = "fix the failing parser test\r";
    record_terminal_input(&state, &id, line);
    control
        .send(crate::runtime::session_runtime::RuntimeCommand::Input {
            data: line.into(),
            accepted: None,
        })
        .await
        .unwrap();
    let received = f._dir.path().join("received");
    until("the process reads the line", || {
        std::fs::read_to_string(&received).is_ok_and(|read| read == line.trim())
    })
    .await;
    drop(held);
    until("the session ends", || phase() == "ended").await;
    let read = || async {
        let stored = f.store.get(id.clone()).await.unwrap().unwrap();
        serde_json::from_value::<metadata::SessionMetadata>(stored).unwrap()
    };
    let saved = read().await;
    assert_eq!(
        (saved.status.as_str(), saved.lifecycle_phase.as_str()),
        ("ended", "ended")
    );

    assert_eq!(saved.label, line.trim(), "a line before the exit is saved");

    let first = state.sessions.lock().unwrap()[&id].runtime.run_generation();
    let strategy = Some(harness::ResumeStrategy::LatestCwd);
    f.application
        .resume_session(&id, strategy, None)
        .await
        .unwrap();
    until("the resumed session ends", || phase() == "ended").await;
    assert_ne!(
        first,
        state.sessions.lock().unwrap()[&id].runtime.run_generation()
    );
    let saved = read().await;
    assert_eq!(
        (saved.status.as_str(), saved.lifecycle_phase.as_str()),
        ("ended", "ended")
    );
    let files = f.application.sql_writes().unwrap().events();
    let kinds: Vec<_> = files
        .read_events(&id)
        .into_iter()
        .map(|e| e.event_type)
        .collect();
    for expected in ["session.created", "session.resumed"] {
        assert!(
            kinds.iter().any(|kind| kind == expected),
            "{expected}: {kinds:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ordinary_continuation_reads_its_predecessor_from_sql() {
    let f = ended("sql-predecessor").await;
    let mut request = git_creation_request(&f.state);
    request.continuation_lineage = Some(crate::metadata::ContinuationLineage {
        lineage_id: f.id.into(),
        predecessor_session_id: f.id.into(),
        continuation_index: 1,
        handover_digest: "a".repeat(64),
    });
    let info = f.application.create_session(request).await.unwrap();
    let lineage = info.continuation_lineage.unwrap();
    assert_eq!(lineage.predecessor_session_id, f.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fenced_successor_cannot_be_resumed_at_admission_or_sql_mutation() {
    let f = ended("sql-fenced-resume").await;
    let (before, generation) = (f.revision().await, f.run());
    // Capture a pre-fence resume plan before inserting the transfer fence so
    // admit_resume is exercised against a pre-planned resume race.
    let (saved, prepared, handle) = f.plan().await;

    let db_path = f
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .root_path()
        .join("session-store")
        .join("v1.sqlite");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute(
            "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
             VALUES (?1, ?1, 'successor', NULL, NULL)",
            [f.id],
        )
        .unwrap();

    let writes = f.application.sql_writes().unwrap();
    let saved_after_fence = SavedSession::read(&writes, f.id).await.unwrap();
    assert!(saved_after_fence.transfer_blocked);

    let resume_res = f
        .application
        .resume_session(f.id, Some(harness::ResumeStrategy::LatestCwd), None)
        .await;
    assert!(
        matches!(
            resume_res,
            Err(SessionError::ConflictWithMessage(msg))
                if msg == "Worktree transferred or launch interrupted. Check the successor before recovery."
        ),
        "expected transfer-blocked conflict on resume_session, got {resume_res:?}"
    );

    // Direct admit_resume must also reject a pre-planned resume once fenced.
    let admit_res =
        admit_resume(&f.state, &saved, "now", &prepared, handle, Some(generation)).await;
    assert!(
        matches!(
            admit_res.map(drop),
            Err(SessionError::ConflictWithMessage(msg))
                if msg == "Worktree transferred or launch interrupted. Check the successor before recovery."
        ),
        "expected transfer-blocked conflict on admit_resume"
    );

    // Transaction-time defense in depth: direct SQL LifecycleMutation::Resume must fail Conflict.
    let mutation_res = f
        .store
        .mutate_internal(
            f.id.into(),
            saved.record.metadata.created_at.clone(),
            None,
            InternalMutation::Lifecycle(LifecycleMutation::Resume {
                exact: false,
                resume: prepared.meta.resume.clone(),
                resume_options: prepared.meta.resume_options.clone(),
                resumed_from: prepared.meta.resumed_from.clone(),
                timestamp: "2026-01-04T00:00:00Z".into(),
            }),
        )
        .await;
    assert!(matches!(mutation_res, Err(StoreError::Conflict)));
    assert_eq!((f.run(), f.revision().await), (generation, before));
}
