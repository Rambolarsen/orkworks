//! Titles, plan paths, provider context and agent patches against an activated
//! SQL workspace, where every JSON record access refuses.
use super::*;
use crate::metadata::PlanSource;
use crate::providers::ProviderObservation;
use crate::runtime::terminal_runtime::{clear_workflow_report_token, set_workflow_report_token};
use crate::session_application::metadata_access::{self, MetadataAccessError, MetadataOperation};
use crate::session_application::sql_attention::tests::{live_handle, Fixture, CREATED, TOKEN};
use crate::session_application::sql_writes::live_write::{Resolved, Write};
use crate::session_application::titles::SessionTitle;
use crate::session_store::test_worker;
use serde_json::{json, Value};
use std::time::Duration;

// Saved with the separators of the platform.
#[cfg(not(windows))]
pub(crate) const PLAN: &str = "docs/superpowers/plans/first.md";
#[cfg(not(windows))]
pub(crate) const OTHER_PLAN: &str = "docs/superpowers/plans/second.md";
#[cfg(not(windows))]
const SPEC: &str = "specs/design.md";
#[cfg(windows)]
pub(crate) const PLAN: &str = r"docs\superpowers\plans\first.md";
#[cfg(windows)]
pub(crate) const OTHER_PLAN: &str = r"docs\superpowers\plans\second.md";
#[cfg(windows)]
const SPEC: &str = r"specs\design.md";

pub(crate) async fn in_repository(id: &'static str) -> Fixture {
    init_repository(Fixture::new(id, "generic", None).await)
}

async fn in_repository_in(id: &'static str, parent: &Path) -> Fixture {
    init_repository(Fixture::new_in(id, "generic", None, parent).await)
}

fn init_repository(f: Fixture) -> Fixture {
    let root = f._dir.path();
    let repo = git2::Repository::init(root).unwrap();
    repo.set_head("refs/heads/main").unwrap();
    let sig = git2::Signature::now("test", "test@example.com").unwrap();
    let tree = repo
        .find_tree(repo.index().unwrap().write_tree().unwrap())
        .unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
        .unwrap();
    drop(tree);
    for path in [PLAN, OTHER_PLAN, SPEC] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "# Document\n").unwrap();
    }
    f
}

impl Fixture {
    pub(crate) fn path(&self) -> String {
        let path = self._dir.path().canonicalize().unwrap();
        path.to_string_lossy().into_owned()
    }

    async fn title(
        &self,
        action: TitleAction,
        title: Option<&str>,
    ) -> Result<SessionTitle, SessionError> {
        let (id, path, title) = (self.id, self.path(), title.map(str::to_owned));
        self.blocking(move |app| app.session_title(id, &path, action, title))
            .await
    }

    async fn report_plan(&self, path: &'static str) -> Result<(), SessionError> {
        let id = self.id;
        self.blocking(move |app| app.report_plan_path(id, path))
            .await
    }

    async fn print_plan(&self, path: &'static str) {
        let id = self.id;
        self.blocking(move |app| app.persist_printed_plan_fallback_with_home(id, path, None))
            .await;
    }

    pub(crate) async fn select(&self, path: &str) -> Result<Value, SessionError> {
        let selection = PlanSelection {
            printed_path: path.into(),
        };
        let selected = self
            .application
            .select_plan_with_home(self.id, selection, None)
            .await?;
        Ok(serde_json::to_value(selected).unwrap())
    }

    async fn access(&self, operation: MetadataOperation) -> Result<Value, MetadataAccessError> {
        let (state, id) = (self.state.clone(), self.id);
        tokio::task::spawn_blocking(move || metadata_access::perform(&state, id, TOKEN, operation))
            .await
            .unwrap()
    }

    async fn patch(&self, revision: &Value, patch: Value) -> Result<Value, MetadataAccessError> {
        self.access(patch_body(revision, patch, false)).await
    }

    async fn plans_saved(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while self.live(|handle| handle.runtime.printed_plans.lock().unwrap().saving) {
            assert!(std::time::Instant::now() < deadline, "plans never saved");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The session ends and leaves the registry, as after a restart.
    pub(crate) async fn end(&self) {
        let mut record = self.store.get(self.id.into()).await.unwrap().unwrap();
        let id = format!("{}-ended", self.id);
        record["id"] = json!(id);
        record["status"] = json!("ended");
        record["lifecycle"] = json!("dead");
        record["lifecyclePhase"] = json!("ended");
        self.store.create(record).await.unwrap();
    }

    fn replace_runtime(&self) -> SessionHandle {
        let info = self.live(|handle| handle.info.clone());
        let (replacement, _commands) = live_handle(info);
        let mut sessions = self.state.sessions.lock().unwrap();
        sessions.insert(self.id.into(), replacement).unwrap()
    }

    pub(crate) fn documents(&self) -> Vec<(String, PlanSource, bool)> {
        let workspace = self.state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().metadata.branch_documents;
        let branch = crate::branch_documents::identity(self._dir.path()).unwrap();
        let documents = store.load(&branch).unwrap();
        let mut documents: Vec<_> = documents
            .into_iter()
            .map(|doc| {
                (
                    doc.reference.relative_path,
                    doc.reference.source,
                    doc.pinned,
                )
            })
            .collect();
        documents.sort_by(|a, b| a.0.cmp(&b.0));
        documents
    }

    fn event_types(&self) -> Vec<String> {
        let kind = |event: Value| event["type"].as_str().unwrap().to_owned();
        self.events().into_iter().map(kind).collect()
    }
}

fn patch_body(revision: &Value, patch: Value, validate_only: bool) -> MetadataOperation {
    let body = json!({"metadataRevision": revision, "patch": patch});
    MetadataOperation::Patch {
        body: serde_json::to_vec(&body).unwrap(),
        validate_only,
    }
}

/// Withdraws the report token even if the test fails.
struct Token(&'static str);
impl Token {
    fn issue(id: &'static str) -> Self {
        set_workflow_report_token(id, TOKEN.into());
        Self(id)
    }
}
impl Drop for Token {
    fn drop(&mut self) {
        clear_workflow_report_token(self.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_is_saved_shown_and_retires_older_label_work() {
    let f = Fixture::new("sql-title", "generic", None).await;
    crate::runtime::terminal_runtime::record_terminal_input(
        &f.state,
        f.id,
        "repair the login redirect\r",
    );
    f.settled().await;
    let epoch = |f: &Fixture| f.state.peon.label_epochs.read().unwrap().get(f.id).copied();
    let before = epoch(&f).unwrap_or(0);
    let saved = f
        .title(TitleAction::Set, Some("  My title "))
        .await
        .unwrap();
    assert_eq!((saved.title.as_str(), saved.automatic), ("My title", false));
    assert_eq!(f.record().await.label, "My title");
    f.live(|handle| assert_eq!(handle.info.label, "My title"));
    assert_eq!(epoch(&f), Some(before + 1));
    assert!(!f.state.peon.label_hint.read().unwrap().contains_key(f.id));

    let read = f.title(TitleAction::Read, None).await.unwrap();
    assert_eq!((read.title.as_str(), read.automatic), ("My title", false));
    let automatic = f.title(TitleAction::Automatic, None).await.unwrap();
    assert_eq!(automatic.title, "repair the login redirect");
    let hints = f.state.peon.label_hint.read().unwrap();
    assert_eq!(hints[f.id].epoch, before + 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_title_does_not_cancel_a_waiting_conversation_reset() {
    for action in [TitleAction::Set, TitleAction::Automatic] {
        let automatic = matches!(action, TitleAction::Automatic);
        let id = ["sql-title-reset", "sql-title-reset-automatic"][usize::from(automatic)];
        let f = Fixture::new(id, "generic", None).await;
        crate::runtime::terminal_runtime::record_terminal_input(
            &f.state,
            f.id,
            "repair the login redirect\r",
        );
        f.settled().await;
        f.report_summary("Refactoring the login flow").await;
        let seen = f.live(|handle| {
            crate::metadata::attention_mutations::SeenSummary::from_live(&handle.info)
        });
        assert!(seen.is_some());
        let epoch = f.state.peon.label_epochs.read().unwrap().get(f.id).copied();
        let held = test_worker::pause(&f.store);
        let writes = f.application.sql_writes().unwrap();
        f.application
            .reset_topic_sql(writes, f.id, seen, epoch.unwrap_or(0));
        // The title waits in the lane until the reset has failed once.
        let title = f.title(action, (!automatic).then_some("New work"));
        let release = async {
            tokio::time::sleep(Duration::from_millis(2_200)).await;
            drop(held);
        };
        let (title, ()) = tokio::join!(title, release);
        let title = title.unwrap().title;
        f.until("cleared summary", |saved| saved.summary.is_none())
            .await;
        assert_eq!(f.record().await.label, title);
        f.live(|handle| {
            assert_eq!(handle.info.label, title);
            assert_eq!(handle.info.summary, None);
        });
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_during_a_title_write_still_retires_the_old_topic() {
    let f = Fixture::new("sql-title-then-reset", "generic", None).await;
    crate::runtime::terminal_runtime::record_terminal_input(
        &f.state,
        f.id,
        "repair the login redirect\r",
    );
    f.settled().await;
    let mut entered = test_worker::hold_next_internal(&f.store, f.id);
    let title = f.title(TitleAction::Automatic, None);
    let reset = async {
        entered.entered().await;
        let (state, id) = (f.state.clone(), f.id);
        let app = SessionApplication::new(state);
        tokio::task::spawn_blocking(move || app.reset_session_topic(id, None))
            .await
            .unwrap();
        // The reset's own first attempt must fail, so it runs as a retry. The
        // pause queues behind the title and ahead of the reset.
        let paused = tokio::task::spawn_blocking(test_worker::queue_pause(&f.store));
        drop(entered);
        let paused = paused.await.unwrap();
        tokio::time::sleep(Duration::from_millis(2_200)).await;
        drop(paused);
    };
    let (title, ()) = tokio::join!(title, reset);
    assert_eq!(title.unwrap().title, "repair the login redirect");
    let placeholder = crate::session_types::placeholder_label(f.id);
    f.until("reset label", |saved| saved.label == placeholder)
        .await;
    f.live(|handle| assert_eq!(handle.info.label, placeholder));
    assert!(!f.state.peon.label_hint.read().unwrap().contains_key(f.id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_typed_during_a_title_write_still_refines_the_title() {
    let f = Fixture::new("sql-title-then-line", "generic", None).await;
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let title = f.title(TitleAction::Automatic, None);
    let line = async {
        held.entered().await;
        crate::runtime::terminal_runtime::record_terminal_input(
            &f.state,
            f.id,
            "repair the login redirect\r",
        );
        drop(held);
    };
    let (title, ()) = tokio::join!(title, line);
    title.unwrap();
    f.settled().await;
    assert_eq!(f.record().await.label, "repair the login redirect");
    let hints = f.state.peon.label_hint.read().unwrap();
    let epochs = f.state.peon.label_epochs.read().unwrap();
    assert_eq!(hints[f.id].text, "repair the login redirect");
    assert_eq!(hints[f.id].epoch, epochs[f.id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stalled_files_fail_only_their_own_write() {
    let f = Fixture::new("sql-resolve-stalled", "generic", None).await;
    let writes = f.application.sql_writes().unwrap();
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (release, stalled) = mpsc::channel::<()>();
    let stalled = Arc::new(Mutex::new(stalled));
    let resolve = |runs: Arc<std::sync::atomic::AtomicUsize>| {
        let stalled = stalled.clone();
        writes.submit(f.id, runtime.clone(), move |_| {
            Step::Resolved(Resolved {
                intent: Box::new(move |_| {
                    runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let _ = stalled.lock().unwrap().recv();
                    Err(())
                }),
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(|_, _, _| ()),
                afterwards: None,
            })
        })
    };
    let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (first, second) = (resolve(runs.clone()), resolve(runs.clone()));
    let title = |title| {
        let writes = &writes;
        let write = Write {
            intent: InternalMutation::UserTitle { title: Some(title) },
            admitted: None,
            recheck: Box::new(|_: &mut View<'_>| Ok(())),
            publish: Box::new(|_, _, _| ()),
            afterwards: None,
        };
        writes.submit(f.id, runtime.clone(), move |_| Step::Write(write))
    };
    // This waited in the lane behind the two stalled reads.
    let saved = title("Still works".to_owned());
    for stalled in [first, second] {
        let failed = stalled.finish().await;
        assert!(matches!(
            failed,
            Err(WriteFailure::Store(StoreError::Expired))
        ));
    }
    saved.finish().await.unwrap();
    assert_eq!(f.record().await.label, "Still works");
    // The second one did not start a thread of its own.
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    // A title needs no files, so it works while the read is still stalled.
    let renamed = f.title(TitleAction::Set, Some("Renamed")).await;
    assert_eq!(renamed.unwrap().title, "Renamed");
    drop(release);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_runtime_adds_no_document_for_a_chosen_plan() {
    let f = in_repository("sql-plan-replaced").await;
    f.select(OTHER_PLAN).await.unwrap();
    let writes = f.application.sql_writes().unwrap();
    let old = f.application.live_runtime(f.id).unwrap();
    let _previous = f.replace_runtime();
    let reference = metadata::PlanReference {
        worktree_root: Some(f.path()),
        relative_path: SPEC.into(),
        source: PlanSource::HookReported,
    };
    let refused = publish_live_document(&writes, f.id, &old, &reference);
    assert_eq!(refused, Err(SessionError::Conflict));
    assert_eq!(f.documents().len(), 1);
    let new = f.application.live_runtime(f.id).unwrap();
    publish_live_document(&writes, f.id, &new, &reference).unwrap();
    assert_eq!(f.documents().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_session_can_be_renamed_and_given_a_plan() {
    let mut f = in_repository("sql-ended-title").await;
    f.end().await;
    f.id = "sql-ended-title-ended";
    let saved = f.title(TitleAction::Set, Some("Finished work")).await;
    assert_eq!(saved.unwrap().title, "Finished work");
    let selected = f.select(PLAN).await.unwrap();
    assert_eq!(selected["branch"], "main");
    assert!(selected["selectionId"].is_string());
    let record = f.record().await;
    assert_eq!(record.label, "Finished work");
    let plan = record.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    assert_eq!(plan.source, PlanSource::UserSelected);
    assert_eq!(
        f.documents(),
        [(PLAN.into(), PlanSource::UserSelected, true)]
    );
    assert_eq!(f.event_types(), ["session.plan_selected_by_user"]);
    // A report needs a running session.
    assert_eq!(f.report_plan(SPEC).await, Err(SessionError::Conflict));

    f.id = "sql-missing";
    let missing = f.title(TitleAction::Set, Some("Nobody")).await;
    assert!(matches!(missing, Err(SessionError::NotFound)));
    assert_eq!(f.state.peon.label_epochs.read().unwrap().get(f.id), None);
    let missing = f.title(TitleAction::Read, None).await;
    assert!(matches!(missing, Err(SessionError::NotFound)));
    assert_eq!(f.select(PLAN).await, Err(SessionError::NotFound));
    assert_eq!(f.report_plan(PLAN).await, Err(SessionError::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_the_store_refused_is_not_shown() {
    let f = Fixture::new("sql-title-failed", "generic", None).await;
    let label = f.live(|handle| handle.info.label.clone());
    let elsewhere = f
        .blocking(move |app| {
            app.session_title(
                "sql-title-failed",
                "/elsewhere",
                TitleAction::Set,
                Some("Lost".into()),
            )
        })
        .await;
    assert!(matches!(elsewhere, Err(SessionError::Conflict)));
    f.store.close().await.unwrap();
    let refused = f.title(TitleAction::Set, Some("Lost")).await;
    assert!(matches!(refused, Err(SessionError::Internal(_))));
    f.live(|handle| assert_eq!(handle.info.label, label));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reported_plan_yields_to_a_chosen_one_but_still_reaches_its_branch() {
    let f = in_repository("sql-plan-report").await;
    f.report_plan(PLAN).await.unwrap();
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    assert_eq!(plan.source, PlanSource::HookReported);
    assert_eq!(f.event_types(), ["session.plan_path_hooked"]);
    let outside = f.report_plan("../outside.md").await;
    assert_eq!(outside, Err(SessionError::EmptyBadRequest));

    f.select(OTHER_PLAN).await.unwrap();
    let revision = f.revision().await;
    f.report_plan(SPEC).await.unwrap();
    f.report_plan("../outside.md").await.unwrap();
    assert_eq!(f.revision().await, revision);
    assert_eq!(
        f.documents(),
        [
            (OTHER_PLAN.into(), PlanSource::UserSelected, true),
            (SPEC.into(), PlanSource::HookReported, false),
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bound_worktree_keeps_plans_from_elsewhere_out() {
    let f = in_repository("sql-plan-bound").await;
    let tasks = tempfile::tempdir().unwrap();
    let feature = tasks.path().join("feature");
    let repo = git2::Repository::open(f._dir.path()).unwrap();
    repo.worktree("feature", &feature, None).unwrap();
    let _token = Token::issue(f.id);
    let revision = f.revision().await;
    let bind = json!({"agentMetadata": {"worktreePath": feature}});
    f.patch(&revision, bind).await.unwrap();
    f.live(|handle| assert!(handle.info.worktree_binding.is_some()));
    let elsewhere = f._dir.path().join(PLAN);
    let elsewhere = f.select(elsewhere.to_str().unwrap()).await;
    assert_eq!(elsewhere, Err(SessionError::Conflict));
    assert_eq!(f.record().await.plan_path, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_follows_the_agents_worktree_until_orkworks_removes_it() {
    use crate::session_store::OrganizationMutationIntent::AttachManagedWorktree;
    let f = in_repository("sql-plan-follow").await;
    let tasks = tempfile::tempdir().unwrap();
    let feature = tasks.path().join("feature");
    let repo = git2::Repository::open(f._dir.path()).unwrap();
    repo.worktree("feature", &feature, None).unwrap();
    std::fs::create_dir_all(feature.join("specs")).unwrap();
    std::fs::write(feature.join(SPEC), "# Feature design\n").unwrap();
    let feature = feature.canonicalize().unwrap();
    let cwd = feature.to_string_lossy().into_owned();
    let reported = &f.state.peon.reported_cwd;
    reported.write().unwrap().insert(f.id.into(), cwd.clone());

    f.report_plan(SPEC).await.unwrap();
    let plan = f.record().await.plan_path.unwrap();
    // Windows can give the folder a short name.
    let root = Path::new(&plan.worktree_root.unwrap()).canonicalize();
    assert_eq!(root.unwrap(), feature);

    let mut attach = crate::session_store::testing_managed_worktree_mutation(f.id, CREATED);
    let AttachManagedWorktree { worktree } = &mut attach.intent else {
        panic!("not a worktree");
    };
    worktree.cleanup_status = crate::session_archive::ManagedWorktreeCleanupStatus::Removed;
    f.store.apply_organization_mutation(attach).await.unwrap();
    f.report_plan(SPEC).await.unwrap();
    let plan = f.record().await.plan_path.unwrap();
    // macOS reaches its temporary folder through a link.
    let root = Path::new(&plan.worktree_root.unwrap()).canonicalize();
    assert_eq!(root.unwrap(), Path::new(&f.path()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_printed_plan_never_waits_and_a_redraw_adds_no_second_write() {
    let f = in_repository("sql-plan-printed").await;
    let held = test_worker::pause(&f.store);
    let idle = f.places();
    for _ in 0..20 {
        let printed = tokio::time::timeout(Duration::from_secs(1), f.print_plan(PLAN));
        printed.await.expect("output waited for the store");
        assert!(f.places() <= idle + 1, "more than one write at a time");
    }
    drop(held);
    f.plans_saved().await;
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    assert_eq!(plan.source, PlanSource::TerminalFallback);
    // A later document of the other kind reaches the branch only.
    let revision = f.revision().await;
    f.print_plan(SPEC).await;
    f.plans_saved().await;
    assert_eq!(f.revision().await, revision);
    let documents = f.documents();
    assert_eq!(documents.len(), 2, "{documents:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_printed_once_is_saved_after_the_store_recovers() {
    let f = in_repository("sql-plan-retried").await;
    let held = test_worker::pause(&f.store);
    f.print_plan(PLAN).await;
    f.print_plan(OTHER_PLAN).await;
    // Past the store's own deadline, so the first attempt must fail.
    tokio::time::sleep(Duration::from_millis(2_200)).await;
    assert!(f.live(|handle| handle.runtime.printed_plans.lock().unwrap().saving));
    drop(held);
    f.plans_saved().await;
    // The first printed plan is the session's; a later one joins its branch.
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    assert!(!f.documents().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_printed_as_the_tool_exits_is_still_saved() {
    let f = in_repository("sql-plan-exit").await;
    // The tool works in a worktree known only from its own reports. The launch
    // directory holds a file of the same name.
    let tasks = tempfile::tempdir().unwrap();
    let feature = tasks.path().join("feature");
    let repo = git2::Repository::open(f._dir.path()).unwrap();
    repo.worktree("feature", &feature, None).unwrap();
    let file = feature.join(PLAN);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "# Feature plan\n").unwrap();
    let feature = feature.canonicalize().unwrap();
    let feature = feature.to_string_lossy().into_owned();
    let reported = &f.state.peon.reported_cwd;
    reported
        .write()
        .unwrap()
        .insert(f.id.into(), feature.clone());
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    f.print_plan(PLAN).await;
    let plans = f.live(|handle| handle.runtime.printed_plans.clone());
    drop(f.state.sessions.lock().unwrap().remove(f.id));
    reported.write().unwrap().remove(f.id);
    drop(lane);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while plans.lock().unwrap().saving {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    assert_eq!(plan.worktree_root, Some(feature));
    assert!(f.documents().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn branch_documents_follow_the_order_of_their_records() {
    let f = in_repository("sql-plan-order").await;
    let writes = f.application.sql_writes().unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let turns: Vec<_> = (0..3)
        .map(|_| writes.document_turn(f.id).unwrap())
        .collect();
    let mut running = Vec::new();
    // Started in the opposite order.
    for (place, turn) in turns.into_iter().enumerate().rev() {
        let order = order.clone();
        running.push(tokio::task::spawn_blocking(move || {
            turn.run(|| order.lock().unwrap().push(place)).unwrap()
        }));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for task in running {
        task.await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), [0, 1, 2]);
}

#[test]
fn printed_plans_keep_their_order_and_stay_bounded() {
    let plan = |path: &str| PrintedPlan {
        document: metadata::PlanReference {
            worktree_root: None,
            relative_path: path.into(),
            source: PlanSource::TerminalFallback,
        },
        branch: None,
        cwd: String::new(),
        binding: None,
    };
    let rest = |plans: &mut PrintedPlans| -> Vec<String> {
        let next = || plans.next().map(|(plan, _)| plan.document.relative_path);
        std::iter::from_fn(next).collect()
    };
    let mut plans = PrintedPlans::default();
    for path in ["a", "b", "a"] {
        plans.printed(plan(path));
    }
    let first = plans.next().unwrap();
    plans.printed(plan("a"));
    plans.failed(first);
    assert_eq!(rest(&mut plans), ["a", "b"]);
    assert!(!plans.saving);
    // The same path from another directory is another plan.
    let mut elsewhere = plan("a");
    elsewhere.cwd = "/elsewhere".into();
    plans.printed(plan("a"));
    plans.printed(elsewhere);
    plans.marks.decided += 1;
    let old = plans.next().unwrap();
    assert_ne!(old.1, plans.marks);
    // Printing it again makes it new, also while its save fails.
    plans.printed(plan("a"));
    plans.failed(old);
    assert_eq!(plans.next().unwrap().1, plans.marks);
    plans.stop();
    assert!(rest(&mut plans).is_empty());
    for path in 0..100 {
        plans.printed(plan(&path.to_string()));
    }
    let first = plans.next().unwrap();
    plans.printed(plan("100"));
    plans.failed(first);
    plans.printed(plan("101"));
    let kept = rest(&mut plans);
    assert_eq!((kept.len(), kept[0].as_str()), (33, "0"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_cleared_after_it_was_printed_stays_cleared() {
    let f = in_repository("sql-plan-patched").await;
    let _token = Token::issue(f.id);
    let revision = f.revision().await;
    // The patch is first in the lane. Both plans were printed before it is saved.
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let clear = json!({"agentMetadata": {"planPath": null}});
    let clear = f.patch(&revision, clear);
    let print = async {
        held.entered().await;
        f.print_plan(PLAN).await;
        f.print_plan(OTHER_PLAN).await;
        drop(held);
    };
    let (cleared, ()) = tokio::join!(clear, print);
    cleared.unwrap();
    f.plans_saved().await;
    assert_eq!(f.record().await.plan_path, None);
    assert!(!f.documents().is_empty());
    // One printed later is the session's again.
    f.print_plan(PLAN).await;
    f.plans_saved().await;
    assert_eq!(f.record().await.plan_path.unwrap().relative_path, PLAN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_printed_plan_does_not_replace_a_reported_one_on_its_branch() {
    let f = in_repository("sql-plan-late").await;
    // The report is first in the lane. The path was printed before it is saved.
    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let report = f.report_plan(OTHER_PLAN);
    let print = async {
        held.entered().await;
        f.print_plan(PLAN).await;
        f.print_plan(SPEC).await;
        drop(held);
    };
    let (reported, ()) = tokio::join!(report, print);
    reported.unwrap();
    f.plans_saved().await;
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, OTHER_PLAN);
    let documents: Vec<_> = f.documents().into_iter().map(|doc| doc.0).collect();
    assert_eq!(documents, [OTHER_PLAN, SPEC]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_printed_on_one_branch_is_not_listed_on_the_next() {
    let f = in_repository("sql-plan-branch").await;
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    f.print_plan(PLAN).await;
    let repo = git2::Repository::open(f._dir.path()).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    repo.branch("next", &head, false).unwrap();
    repo.set_head("refs/heads/next").unwrap();
    drop(lane);
    f.plans_saved().await;
    assert!(f.record().await.plan_path.is_some());
    assert!(f.documents().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_title_neither_ends_naming_nor_survives_a_reset() {
    let f = Fixture::new("sql-title-lost", "generic", None).await;
    crate::runtime::terminal_runtime::record_terminal_input(
        &f.state,
        f.id,
        "repair the login redirect\r",
    );
    f.settled().await;
    let hint = |f: &Fixture| f.state.peon.label_hint.read().unwrap().get(f.id).cloned();
    let epoch = |f: &Fixture| f.state.peon.label_epochs.read().unwrap()[f.id];
    assert!(hint(&f).is_some());
    let held = test_worker::pause(&f.store);
    let lost = f.title(TitleAction::Set, Some("Lost")).await;
    assert!(matches!(lost, Err(SessionError::Internal(_))));
    assert_eq!(hint(&f).unwrap().epoch, epoch(&f));

    let (app, id) = (SessionApplication::new(f.state.clone()), f.id);
    let reset = move || app.reset_session_topic(id, None);
    tokio::task::spawn_blocking(reset).await.unwrap();
    // This fails while the reset waits for its second attempt.
    let lost = f.title(TitleAction::Set, Some("Lost again")).await;
    assert!(matches!(lost, Err(SessionError::Internal(_))));
    drop(held);
    let placeholder = crate::session_types::placeholder_label(f.id);
    f.until("reset label", |saved| saved.label == placeholder)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_printed_plan_does_not_restore_one_the_tool_cleared() {
    let f = in_repository("sql-plan-cleared").await;
    // The event a harness report leaves when it clears its plan.
    let cleared = metadata::Event {
        event_type: "session.plan_path_cleared".into(),
        timestamp: CREATED.into(),
        status: "running".into(),
        observed_status: None,
        confidence: Some(1.0),
        summary: None,
        source: Some("agent".into()),
        recommendation_id: None,
    };
    let events = f.application.sql_writes().unwrap().events();
    events.append_event(f.id, &cleared);
    f.print_plan(PLAN).await;
    f.plans_saved().await;
    assert_eq!(f.record().await.plan_path, None);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reporting_helper_saves_an_agents_summary_in_a_sqlite_workspace() {
    let f = in_repository("sql-helper").await;
    let _token = Token::issue(f.id);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = crate::http::session_metadata_handlers::routes().with_state(f.state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let run = |command: &'static str, input: String| async move {
        use tokio::io::AsyncWriteExt;
        let (marker, protocol) = crate::runtime::agent_reporting::MARKER;
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/session-metadata.py");
        let mut child = tokio::process::Command::new("python3")
            .args([script, command])
            .env_remove("ORKWORKS_SESSION_METADATA_API_VERSION")
            .env(marker, protocol)
            .env("ORKWORKS_SESSION_ID", "sql-helper")
            .env("ORKWORKS_PORT", port.to_string())
            .env("ORKWORKS_REPORT_TOKEN", TOKEN)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).await.unwrap();
        drop(stdin);
        let output = child.wait_with_output();
        let output = tokio::time::timeout(std::time::Duration::from_secs(20), output);
        let output = output.await.unwrap().unwrap();
        let body = serde_json::from_slice::<serde_json::Value>(&output.stdout).ok();
        (output.status.code(), body)
    };

    let revision = f.revision().await;
    let (code, checked) = run("bootstrap", String::new()).await;
    assert_eq!(
        (code, &checked.unwrap()["validated"]),
        (Some(0), &json!(true))
    );
    assert_eq!(f.revision().await, revision);

    let patch = json!({"metadataRevision": revision,
        "patch": {"agentMetadata": {"summary": "Port is taken"}}});
    assert_eq!(run("patch", patch.to_string()).await.0, Some(0));
    assert_eq!(f.record().await.summary.as_deref(), Some("Port is taken"));
    // The same revision again is a conflict, which the helper never retries.
    assert_eq!(run("patch", patch.to_string()).await.0, Some(3));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_patch_is_saved_shown_and_revisioned() {
    let f = in_repository("sql-patch").await;
    let _token = Token::issue(f.id);
    let read = f.access(MetadataOperation::Read).await.unwrap();
    let revision = &read["metadataRevision"];
    let patch = json!({
        "attentionState": {"observedStatus": "blocked", "needsUserInput": true,
            "detectedQuestion": "Which port?", "suggestedOptions": null},
        "agentMetadata": {
            "workFields": {"task": "Move the port", "nextAction": "Ask", "workPhase": "review",
                "blockerDescription": null, "failedCommand": null, "failedTest": null},
            "summary": "Port is taken", "planPath": PLAN},
    });
    let checked = f.access(patch_body(revision, patch.clone(), true)).await;
    assert_eq!(checked.unwrap()["validated"], true);
    assert_eq!(&f.revision().await, revision);

    let saved = f.patch(revision, patch.clone()).await.unwrap();
    assert_eq!(saved["metadataRevision"], f.revision().await);
    assert_ne!(&saved["metadataRevision"], revision);
    assert_eq!(saved["planPath"]["source"], "agent_reported");
    let record = f.record().await;
    assert_eq!(record.task, "Move the port");
    assert_eq!(record.summary.as_deref(), Some("Port is taken"));
    assert!(record.provenance.attention_updated_at.is_some());
    f.live(|handle| {
        assert_eq!(
            handle.info.detected_question.as_deref(),
            Some("Which port?")
        );
        assert_eq!(handle.info.work_phase, "review");
        assert_eq!(handle.info.summary.as_deref(), Some("Port is taken"));
    });
    assert_eq!(
        f.documents(),
        [(PLAN.into(), PlanSource::AgentReported, false)]
    );

    for validate_only in [false, true] {
        let stale = f.access(patch_body(revision, patch.clone(), validate_only));
        assert_eq!(stale.await, Err(MetadataAccessError::Conflict));
    }
    let current = f.revision().await;
    let bad = json!({"agentMetadata": {"planPath": "missing.md"}});
    let bad = f.patch(&current, bad).await;
    assert_eq!(bad, Err(MetadataAccessError::BadRequest));
    clear_workflow_report_token(f.id);
    let refused = f.patch(&current, patch).await;
    assert_eq!(refused, Err(MetadataAccessError::Unauthorized));
    let refused = f.access(MetadataOperation::Read).await;
    assert_eq!(refused, Err(MetadataAccessError::Unauthorized));
    assert_eq!(f.revision().await, current);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reported_checkpoint_keeps_its_git_evidence() {
    let f = in_repository("sql-patch-checkpoint").await;
    let _token = Token::issue(f.id);
    let head = git2::Repository::open(f._dir.path()).unwrap();
    let head = head.head().unwrap().target().unwrap().to_string();
    let commit = json!({"agentMetadata": {
        "checkpointBoundary": "commit", "summary": "Committed the port change"}});
    f.patch(&f.revision().await, commit).await.unwrap();
    let saved = f.store.get(f.id.into()).await.unwrap().unwrap();
    let checkpoint = &saved["handoverCheckpoint"];
    assert_eq!(checkpoint["reportedBoundary"], "commit");
    assert_eq!(checkpoint["headOid"], head);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_cannot_leave_a_worktree_orkworks_manages() {
    let f = in_repository("sql-patch-managed").await;
    let attach = crate::session_store::testing_managed_worktree_mutation(f.id, CREATED);
    f.store.apply_organization_mutation(attach).await.unwrap();
    let _token = Token::issue(f.id);
    let revision = f.revision().await;
    for worktree in [json!(f.path()), Value::Null] {
        let leave = json!({"agentMetadata": {"worktreePath": worktree}});
        for validate_only in [false, true] {
            let refused = f.access(patch_body(&revision, leave.clone(), validate_only));
            assert_eq!(refused.await, Err(MetadataAccessError::Conflict));
        }
    }
    let summary = json!({"agentMetadata": {"summary": "Still allowed"}});
    f.patch(&revision, summary).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_runtime_keeps_waiting_reports_out_of_its_successor() {
    let f = in_repository("sql-patch-replaced").await;
    let _token = Token::issue(f.id);
    let before = f.revision().await;
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    let summary = json!({"agentMetadata": {"summary": "Too late"}});
    let patched = f.patch(&before, summary);
    let reported = f.report_plan(PLAN);
    let replaced = async {
        // The lane guard, this probe and both waiting writes.
        while Arc::strong_count(&f.store.session_lane(f.id).unwrap()) < 4 {
            tokio::task::yield_now().await;
        }
        let previous = f.replace_runtime();
        drop(lane);
        previous
    };
    let (patched, reported, _previous) = tokio::join!(patched, reported, replaced);
    assert_eq!(patched, Err(MetadataAccessError::Unauthorized));
    assert_eq!(reported, Err(SessionError::Conflict));
    assert_eq!(f.revision().await, before);
    f.live(|handle| assert_eq!(handle.info.summary, None));
    assert!(f.events().is_empty());
    assert!(f.documents().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_store_publishes_no_plan_and_no_patch() {
    let f = in_repository("sql-patch-failed").await;
    let _token = Token::issue(f.id);
    let revision = f.revision().await;
    f.store.close().await.unwrap();
    let patch = json!({"agentMetadata": {"summary": "Lost", "planPath": PLAN}});
    let refused = f.patch(&revision, patch).await;
    assert_eq!(refused, Err(MetadataAccessError::Internal));
    let refused = f.report_plan(PLAN).await;
    assert!(matches!(refused, Err(SessionError::Internal(_))));
    let refused = f.select(PLAN).await;
    assert!(matches!(refused, Err(SessionError::Internal(_))));
    f.print_plan(PLAN).await;
    f.live(|handle| assert_eq!(handle.info.summary, None));
    assert!(f.events().is_empty());
    assert!(f.documents().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resolved_write_is_refused_if_its_record_changed_or_its_caller_left() {
    let f = Fixture::new("sql-resolved", "generic", None).await;
    let writes = f.application.sql_writes().unwrap();
    let runtime = f.application.live_runtime(f.id).unwrap();
    let submit = |changed: bool| {
        let (store, id) = (f.store.clone(), f.id);
        writes.submit(f.id, runtime.clone(), move |_| {
            Step::Resolved(Resolved {
                intent: Box::new(move |_| {
                    let title = |title: &str| InternalMutation::UserTitle {
                        title: Some(title.into()),
                    };
                    if changed {
                        let other =
                            store.mutate_internal(id.into(), CREATED.into(), None, title("Other"));
                        let tasks = tokio::runtime::Handle::current();
                        tasks.block_on(other).unwrap();
                    }
                    Ok(title("Resolved"))
                }),
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(|_, _, _| panic!("a refused write was shown")),
                afterwards: Some(Box::new(|_, _, _| panic!("a refused write was followed"))),
            })
        })
    };
    let refused: Result<(), _> = submit(true).finish().await;
    assert!(matches!(
        refused,
        Err(WriteFailure::Store(StoreError::Conflict))
    ));
    assert_eq!(f.record().await.label, "Other");

    let mut held = test_worker::hold_next_internal(&f.store, f.id);
    let blocker = f.application.live_runtime(f.id).unwrap();
    let blocking = writes.submit(f.id, blocker, |_| {
        Step::Write(Write {
            intent: InternalMutation::UserTitle {
                title: Some("First".into()),
            },
            admitted: None,
            recheck: Box::new(|_| Ok(())),
            publish: Box::new(|_, _, _| ()),
            afterwards: None,
        })
    });
    held.entered().await;
    drop(submit(false));
    drop(held);
    blocking.finish().await.unwrap();
    f.settled().await;
    assert_eq!(f.record().await.label, "First");
}

async fn observe_as(
    f: &Fixture,
    view: &AttemptContextView,
    capture: &PeonOutputCaptureIdentity,
    provider: &'static str,
) -> Option<PeonInferencePersistenceResult> {
    let (view, capture) = (view.clone(), capture.clone());
    f.blocking(move |app| {
        let provider = ProviderObservation {
            provider_id: provider.into(),
            provider_label: provider.into(),
            provider_model: None,
            provider_state: "healthy".into(),
        };
        app.persist_peon_observation(&view, &capture, None, Some(&provider), None, CREATED)
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_context_is_saved_only_for_the_current_attempt() {
    let _guard = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-provider", "generic", None).await;
    let runtime = f.application.live_runtime(f.id).unwrap();
    let (attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime.clone());
    let capture = f.live(|handle| PeonOutputCaptureIdentity {
        input_generation: handle.runtime.next_prompt.input_revision(),
        min_revision: handle.runtime.min_peon_output_revision,
        first_revision: handle.runtime.min_peon_output_revision,
        last_revision: handle.runtime.peon_output_revision,
        runtime_instance_id: runtime.runtime_instance_id.clone(),
        run_generation: runtime.run_generation,
    });
    let observe = |provider| observe_as(&f, &view, &capture, provider);
    // A Peon attempt ends as soon as its result is handed over.
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    assert!(observe("local").await.is_some());
    drop(attempt);
    drop(lane);
    f.settled().await;
    assert_eq!(f.record().await.provider_id.as_deref(), Some("local"));

    assert!(observe("ended").await.is_none());
    let revision = f.revision().await;

    // The same answer changes nothing. New input makes a result stale.
    let (_attempt, view) =
        crate::runtime::peon_runtime::begin_test_attempt(&f.state, f.id, runtime.clone());
    let observe = |provider| observe_as(&f, &view, &capture, provider);
    assert!(observe("local").await.is_some());
    f.settled().await;
    assert_eq!(f.revision().await, revision);
    let lane = f.store.session_lane(f.id).unwrap().lock_owned().await;
    assert!(observe("stale").await.is_some());
    f.live(|handle| handle.runtime.next_prompt.input(chrono::Utc::now()));
    drop(lane);
    f.settled().await;
    assert_eq!(f.record().await.provider_id.as_deref(), Some("local"));
    assert!(observe("stale").await.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fenced_or_unowned_root_agent_patch_is_rejected_by_validate_and_apply() {
    let f = in_repository("sql-desc-fence").await;
    set_workflow_report_token(f.id, TOKEN.to_string());
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("linked-wt");
    {
        let repo = git2::Repository::open(f._dir.path()).unwrap();
        repo.worktree("desc-fence", &wt_dir, None).unwrap();
    }
    let canonical_wt = crate::session_location::canonical_git_path(&wt_dir).unwrap();
    let wt_str = canonical_wt.to_string_lossy().into_owned();

    // 0. While existing worktree_binding is None, another session claiming wt_str must
    //    independently reject target-only worktreePath binding on validate_only and apply.
    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        let _leases = org
            .acquire_transfer_root_and_leases("other-owner", &wt_str)
            .unwrap();
    }
    let rev = json!(f.revision().await);
    assert!(f.record().await.worktree_binding.is_none());
    assert!(matches!(
        f.access(patch_body(
            &rev,
            json!({"agentMetadata": {"worktreePath": wt_str}}),
            true
        ))
        .await,
        Err(MetadataAccessError::Conflict)
    ));
    assert!(matches!(
        f.patch(&rev, json!({"agentMetadata": {"worktreePath": wt_str}}))
            .await,
        Err(MetadataAccessError::Conflict)
    ));
    {
        let workspace = f.state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .unwrap()
            .metadata
            .organization
            .release_root(&wt_str, "other-owner")
            .unwrap();
    }

    // 1. Bind the session to the linked worktree while unowned (succeeds).
    let rev = json!(f.revision().await);
    f.patch(&rev, json!({"agentMetadata": {"worktreePath": wt_str}}))
        .await
        .unwrap();
    assert_eq!(
        f.record()
            .await
            .worktree_binding
            .as_ref()
            .map(|b| b.root.as_str()),
        Some(wt_str.as_str())
    );

    // 2. Another session acquires the root-<sha256>.owner claim for wt_str.
    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        let _leases = org
            .acquire_transfer_root_and_leases("other-owner", &wt_str)
            .unwrap();
    }

    // Both validate_only and apply must reject clearing OR re-setting worktreePath when root is not owned.
    let rev = json!(f.revision().await);
    assert!(matches!(
        f.access(patch_body(
            &rev,
            json!({"agentMetadata": {"worktreePath": null}}),
            true
        ))
        .await,
        Err(MetadataAccessError::Conflict)
    ));
    assert!(matches!(
        f.patch(&rev, json!({"agentMetadata": {"worktreePath": null}}))
            .await,
        Err(MetadataAccessError::Conflict)
    ));
    assert!(matches!(
        f.access(patch_body(
            &rev,
            json!({"agentMetadata": {"worktreePath": wt_str}}),
            true
        ))
        .await,
        Err(MetadataAccessError::Conflict)
    ));

    // Release root claim so we test transfer_fences independently.
    {
        let workspace = f.state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .unwrap()
            .metadata
            .organization
            .release_root(&wt_str, "other-owner")
            .unwrap();
    }

    // 3. Insert a transfer_fences row for this session.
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
             VALUES (?1, ?1, 'successor', ?2, '2026-01-02T00:00:00Z')",
            rusqlite::params![f.id, wt_str],
        )
        .unwrap();

    // Both validate_only and apply must reject worktreePath mutation when transfer_blocked is true.
    let rev = json!(f.revision().await);
    assert!(matches!(
        f.access(patch_body(
            &rev,
            json!({"agentMetadata": {"worktreePath": null}}),
            true
        ))
        .await,
        Err(MetadataAccessError::Conflict)
    ));
    assert!(matches!(
        f.patch(&rev, json!({"agentMetadata": {"worktreePath": null}}))
            .await,
        Err(MetadataAccessError::Conflict)
    ));

    // Non-worktree summary patch remains allowed on a live fenced session.
    let updated = f
        .patch(
            &rev,
            json!({"agentMetadata": {"summary": "Allowed while fenced"}}),
        )
        .await
        .unwrap();
    assert_eq!(updated["summary"], "Allowed while fenced");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_patch_recheck_rejects_root_claimed_after_intent_resolution() {
    let f = in_repository("sql-desc-recheck-root").await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("recheck-wt");
    {
        let repo = git2::Repository::open(f._dir.path()).unwrap();
        repo.worktree("desc-recheck", &wt_dir, None).unwrap();
    }
    let canonical_wt = crate::session_location::canonical_git_path(&wt_dir).unwrap();
    let wt_str = canonical_wt.to_string_lossy().into_owned();

    let writes = f.application.sql_writes().unwrap();
    let runtime = f.live(|handle| handle.runtime.identity());
    let org = {
        let workspace = f.state.workspace.lock().unwrap();
        workspace.as_ref().unwrap().metadata.organization.clone()
    };
    let rev = f.revision().await;
    let envelope: AgentPatchEnvelope = serde_json::from_value(json!({
        "metadataRevision": rev,
        "patch": { "agentMetadata": { "worktreePath": wt_str } }
    }))
    .unwrap();

    // `admit` runs once before `intent` (while `wt_str` is unowned so `intent` succeeds)
    // and once inside `recheck` right before `ExecutionGrant`: claim the root for another
    // session right before `recheck` validates ownership.
    let admit_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let admit_calls_hook = admit_calls.clone();
    let org_hook = org.clone();
    let wt_hook = wt_str.clone();
    let result = tokio::task::spawn_blocking(move || {
        apply_agent_patch_sql(
            &writes,
            f.id,
            runtime,
            envelope,
            move |_| {
                if admit_calls_hook.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                    let _leases = org_hook
                        .acquire_transfer_root_and_leases("transfer-successor", &wt_hook)
                        .unwrap();
                }
                true
            },
            |_| true,
        )
    })
    .await
    .unwrap();

    assert!(matches!(result, Err(AgentPatchError::Conflict)));
    assert_eq!(admit_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(
        f.record().await.worktree_binding.is_none(),
        "recheck must prevent committing a worktreeBinding after another session claimed the root"
    );
    org.release_root(&wt_str, "transfer-successor").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sql_plan_selection_and_fallback_resolve_shell_home_and_reject_outside_home() {
    let Some(home) = crate::test_support::isolated_git_fixture::home(
        "session_application::sql_descriptive::tests::sql_plan_selection_and_fallback_resolve_shell_home_and_reject_outside_home",
        "orkworks-sql-plan-home-",
        "sql_descriptive_tests.rs",
    )
    .await
    else {
        return;
    };
    let f = in_repository_in("sql-shell-home", &home).await;
    std::fs::write(home.join("outside-shell.md"), "# Outside\n").unwrap();
    let repo_name = f
        ._dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let shell_plan = format!("~/{repo_name}/docs/superpowers/plans/first.md");
    let shell_spec = format!("~/{repo_name}/specs/design.md");

    assert!(matches!(
        f.application
            .select_plan_with_home(
                f.id,
                PlanSelection {
                    printed_path: "~/outside-shell.md".into(),
                },
                Some(home.clone()),
            )
            .await,
        Err(SessionError::Conflict)
    ));
    assert!(f.record().await.plan_path.is_none());

    let home_for_fallback = home.clone();
    f.blocking(move |app| {
        app.persist_printed_plan_fallback_with_home(
            "sql-shell-home",
            "~/outside-shell.md",
            Some(&home_for_fallback),
        );
    })
    .await;
    f.plans_saved().await;
    assert!(f.record().await.plan_path.is_none());

    let home_for_fallback = home.clone();
    let shell_spec_for_fallback = shell_spec.clone();
    f.blocking(move |app| {
        app.persist_printed_plan_fallback_with_home(
            "sql-shell-home",
            &shell_spec_for_fallback,
            Some(&home_for_fallback),
        );
    })
    .await;
    f.plans_saved().await;
    let fallback_plan = f.record().await.plan_path.unwrap();
    assert_eq!(fallback_plan.source, PlanSource::TerminalFallback);
    assert_eq!(fallback_plan.relative_path, SPEC);

    let selected = f
        .application
        .select_plan_with_home(
            f.id,
            PlanSelection {
                printed_path: shell_plan,
            },
            Some(home),
        )
        .await
        .unwrap();
    assert_eq!(selected.branch.as_deref(), Some("main"));
    let chosen = f.record().await.plan_path.unwrap();
    assert_eq!(chosen.source, PlanSource::UserSelected);
    assert_eq!(chosen.relative_path, PLAN);
}
