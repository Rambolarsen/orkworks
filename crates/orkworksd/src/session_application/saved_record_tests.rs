//! Readers of one session against an activated SQL workspace, where every JSON
//! record access refuses.
use super::*;
use crate::branch_documents::DocumentKind;
use crate::runtime::session_runtime::RuntimeCommand;
use crate::session_application::sql_attention::tests::{Fixture, CREATED};
use crate::session_application::sql_descriptive::tests::{in_repository, OTHER_PLAN, PLAN};
use crate::session_projection::{LocationInputs, SessionProjection};
use serde_json::json;
use std::time::Instant;

const DOCUMENT: &str = "# Document\n";

impl Fixture {
    async fn content(&self, id: &str, kind: Option<DocumentKind>) -> Result<String, String> {
        let id = id.to_owned();
        self.blocking(move |app| app.read_document_content(&id, kind, None))
            .await
    }

    fn writes(&self) -> Arc<SessionWrites> {
        self.application.sql_writes().unwrap()
    }

    async fn is_held(&self, held: bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.writes().is_writing(self.id) != held {
            assert!(Instant::now() < deadline, "lane never became held={held}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn review(&self) -> tokio::task::JoinHandle<Result<(), String>> {
        let (application, id) = (SessionApplication::new(self.state.clone()), self.id);
        tokio::spawn(async move { application.request_document_review(id, None, None).await })
    }

    async fn delivered(&mut self) -> String {
        let command = tokio::time::timeout(Duration::from_secs(10), self.commands.recv()).await;
        let Ok(Some(RuntimeCommand::Input { data, accepted })) = command else {
            panic!("no prompt reached the terminal");
        };
        accepted.unwrap().send(Ok(())).unwrap();
        data
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_and_an_ended_session_answer_their_readers() {
    let f = in_repository("sql-read").await;
    f.select(PLAN).await.unwrap();
    f.end().await;
    let root = f._dir.path().canonicalize().unwrap();
    for id in ["sql-read", "sql-read-ended"] {
        let plan = f.blocking(move |app| app.read_plan_content(id)).await;
        assert_eq!(plan, Ok(DOCUMENT.into()), "{id}");
        let wanted = Some(DocumentKind::Implementation);
        assert_eq!(f.content(id, wanted).await, Ok(DOCUMENT.into()), "{id}");
        let state = f.state.clone();
        let subject = f.blocking(move |_| crate::session_location::subject(&state, id));
        assert_eq!(subject.await.unwrap().0, root, "{id}");
    }
    let missing = f.blocking(|app| app.read_plan_content("sql-read-unknown"));
    assert_eq!(missing.await, Err(SessionError::NotFound));

    f.store.close().await.unwrap();
    let failed = f.blocking(|app| app.read_plan_content("sql-read")).await;
    assert!(matches!(failed, Err(SessionError::Internal(_))));
    let failed = f.content("sql-read-ended", None).await;
    assert_eq!(failed, Err(ReadFailure::Unavailable.message().into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_names_the_plan_that_was_chosen_when_it_was_sent() {
    let mut f = in_repository("sql-review").await;
    f.select(PLAN).await.unwrap();
    let gate = f.live(|handle| handle.runtime.input_gate.clone());
    let typing = gate.lock_owned().await;
    let review = f.review();
    f.is_held(true).await;
    let (application, id) = (SessionApplication::new(f.state.clone()), f.id);
    let choice = tokio::spawn(async move {
        let printed_path = OTHER_PLAN.into();
        let selection = crate::session_application::PlanSelection { printed_path };
        application
            .select_plan_with_home(id, selection, None)
            .await
            .map(|_| ())
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, PLAN);
    drop(typing);
    let prompt = f.delivered().await;
    assert!(prompt.contains(PLAN), "{prompt}");
    assert_eq!(review.await.unwrap(), Ok(()));
    choice.await.unwrap().unwrap();
    let plan = f.record().await.plan_path.unwrap();
    assert_eq!(plan.relative_path, OTHER_PLAN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_that_takes_no_input_does_not_hold_up_other_writes() {
    let mut f = in_repository("sql-review-stuck").await;
    f.select(PLAN).await.unwrap();
    let gate = f.live(|handle| handle.runtime.input_gate.clone());
    let typing = gate.lock_owned().await;
    let review = f.review();
    f.is_held(true).await;
    f.is_held(false).await;
    f.select(OTHER_PLAN).await.unwrap();
    drop(typing);
    assert!(review.await.unwrap().is_err());
    assert!(f.commands.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_document_choice_of_an_ended_session_can_be_reset() {
    let f = in_repository("sql-pin").await;
    f.select(PLAN).await.unwrap();
    f.end().await;
    assert!(f.documents().iter().any(|(_, _, pinned)| *pinned));
    let id = "sql-pin-ended";
    let reset = move |app: SessionApplication| {
        app.reset_document_pin(id, DocumentKind::Implementation, None)
    };
    f.blocking(reset).await.unwrap();
    assert!(f.documents().iter().all(|(_, _, pinned)| !*pinned));

    let (documents, storage) = {
        let workspace = f.state.workspace.lock().unwrap();
        let metadata = &workspace.as_ref().unwrap().metadata;
        (metadata.branch_documents.clone(), metadata.root_path())
    };
    let file = std::fs::read_dir(storage.join("branch-documents")).unwrap();
    let file = file.map(|entry| entry.unwrap().path());
    let file = file.filter(|path| path.is_file()).next().unwrap();
    std::fs::write(&file, "{broken").unwrap();
    let root = f._dir.path().canonicalize().unwrap();
    let state = f.state.clone();
    let recovery = f.blocking(move |_| {
        let info = SavedRecord::read(&state, id).unwrap().unwrap().info();
        let inputs = LocationInputs::capture_with_remembered(&state, id, Some(&info)).unwrap();
        inputs.bind_recovery(&documents.recovery_id(&root).unwrap())
    });
    let recovery = recovery.await;
    let reset = move |app: SessionApplication| app.reset_invalid_documents(id, &recovery);
    f.blocking(reset).await.unwrap();
    assert_ne!(std::fs::read(&file).ok(), Some(b"{broken".to_vec()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_started_session_shows_its_worktree_until_orkworks_removes_it() {
    use crate::session_archive::{ManagedWorktreeCleanupStatus as Cleanup, SessionState};
    let f = in_repository("sql-started").await;
    let mut record = f.record().await;
    record.id = "sql-started-owner".into();
    let worktree = ManagedWorktreeRecord {
        root: f.path(),
        common_dir: format!("{}/.git", f.path()),
        branch: "orkworks/test".into(),
        base_ref: "main".into(),
        managed_hook_files: vec![],
        hook_note: None,
        cleanup_status: Cleanup::Active,
        cleanup_note: None,
    };
    let writes = f.writes();
    let created = writes.create_record(&record, Some(worktree)).await;
    created.unwrap();
    let mut info = SessionInfo::baseline_from_metadata(&record);
    let projection = SessionProjection::new(f.state.clone());
    projection.project_started(&mut info).await;
    let shown = &info.organization;
    assert_eq!(shown.session_state, Some(SessionState::Active));
    assert!(shown.session_action_token.is_some());
    let branch = shown.managed_worktree.as_ref().map(|wt| wt.branch.as_str());
    assert_eq!(branch, Some("orkworks/test"));

    let subject = |state: Arc<AppState>| {
        f.blocking(move |_| crate::session_location::subject(&state, "sql-started-owner"))
    };
    subject(f.state.clone()).await.unwrap();
    let removed = writes.record_worktree_cleanup(&record.id, CREATED, Cleanup::Removed, None);
    removed.await.unwrap();
    let refused = subject(f.state.clone()).await.unwrap_err();
    assert!(refused.contains("orkworks/test"), "{refused}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn routes_tell_an_unknown_session_from_a_store_that_does_not_answer() {
    // The image route takes only canonical session IDs.
    const SAVED: &str = "5b0f1a52-7f0e-4d0a-9c63-0d2f7a1b9e44";
    const UNKNOWN: &str = "0c8c1b7e-3a55-4b0e-8f0b-6b1d2f9a7c10";
    let f = in_repository("sql-routes").await;
    let mut record = f.record().await;
    record.id = SAVED.into();
    f.writes().create_record(&record, None).await.unwrap();
    let _token = crate::test_support::open_plan_token::set("sql-reader-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = crate::build_router(f.state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::new();
    let workspace = {
        let mut workspace = f.state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        let identity = crate::workspace_runtime::WorkspaceIdentity::resolve(&ws.path);
        ws.adopted_identity = Some(Arc::new(identity.unwrap()));
        ws.path.display().to_string()
    };
    let statuses = |id: &'static str| {
        let (client, workspace) = (client.clone(), workspace.clone());
        async move {
            let url = |route: &str| format!("http://{address}/sessions/{id}/{route}");
            let sent = |request: reqwest::RequestBuilder| async move {
                let request = request.header("x-orkworks-open-plan-token", "sql-reader-token");
                request.send().await.unwrap().status().as_u16()
            };
            let images = json!({
                "expectedWorkspacePath": workspace,
                "images": [{"name": "a.png", "mimeType": "image/png", "dataBase64": "AA=="}],
            });
            [
                sent(client.get(url("startup-diagnostics"))).await,
                sent(client.get(url("summary-log"))).await,
                sent(client.post(url("rate-limits")).json(&json!({}))).await,
                sent(client.post(url("images")).json(&images)).await,
            ]
        }
    };
    assert_eq!(statuses(SAVED).await, [200, 200, 400, 409]);
    assert_eq!(statuses(UNKNOWN).await, [404, 200, 404, 404]);
    f.store.close().await.unwrap();
    assert_eq!(statuses(SAVED).await, [503; 4]);
    // A running session still answers for itself where it can.
    assert_eq!(statuses("sql-routes").await[0], 200);
    server.abort();
}
