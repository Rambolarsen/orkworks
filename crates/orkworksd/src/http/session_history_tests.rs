use crate::http::api_auth::{require_api_access, ApiAccess, RENDERER_TOKEN_HEADER};
use crate::session_store::SessionStore;
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    middleware,
    routing::get,
    Router,
};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "history-test-renderer-token";
const WORKSPACE: &str = "/workspace";
const CREATED: &str = "2026-01-01T00:00:00Z";
const PAGE_BYTES: usize = 256 * 1024;
const DETAIL_BYTES: usize = 2 * 1024 * 1024;

fn document(id: &str, title: &str, status: &str) -> Value {
    let mut metadata =
        crate::test_support::test_session_metadata(id, title, WORKSPACE, status, CREATED, CREATED);
    metadata.harness = "codex".into();
    metadata.repo_root = Some("/fixture/repo".into());
    metadata.branch = Some("recorded".into());
    if status == "ended" {
        metadata.lifecycle = "dead".into();
        metadata.lifecycle_phase = "ended".into();
    } else {
        metadata.lifecycle = "alive".into();
        metadata.lifecycle_phase = "active".into();
    }
    serde_json::to_value(metadata).unwrap()
}

async fn fixture() -> (tempfile::TempDir, Arc<SessionStore>, Router) {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SessionStore::initialize(root.path().to_path_buf(), WORKSPACE.into())
            .await
            .unwrap(),
    );
    let router = Router::new()
        .route(
            "/sessions/history",
            get(super::session_history_handlers::list_history),
        )
        .route(
            "/sessions/:id",
            get(super::session_history_handlers::get_session_detail),
        )
        .layer(middleware::from_fn_with_state(
            ApiAccess::enforced(TOKEN.into()),
            require_api_access,
        ))
        .with_state(store.clone());
    (root, store, router)
}

async fn request(
    router: &Router,
    path: &str,
    token: Option<&str>,
    origin: Option<&str>,
) -> (StatusCode, Bytes) {
    let mut request = Request::builder().uri(path);
    if let Some(token) = token {
        request = request.header(RENDERER_TOKEN_HEADER, token);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), DETAIL_BYTES + 1)
        .await
        .unwrap();
    (status, bytes)
}

async fn page(router: &Router, query: &str) -> Value {
    let (status, bytes) = request(
        router,
        &format!("/sessions/history{query}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(bytes.len() <= PAGE_BYTES);
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn a_page_whose_time_ran_out_is_read_once_more() {
    let (_root, store, router) = fixture().await;
    store
        .create(document("a", "Typing tests", "ended"))
        .await
        .unwrap();
    let paused = crate::session_store::test_worker::pause(&store);
    let release = async {
        // The first read expires after two seconds, the second one after four.
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        drop(paused);
    };
    let (page, ()) = tokio::join!(page(&router, ""), release);
    assert_eq!(page["rows"][0]["id"], "a");

    let _paused = crate::session_store::test_worker::pause(&store);
    let (status, bytes) = request(&router, "/sessions/history", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(String::from_utf8_lossy(&bytes).contains("history_unavailable"));
}

#[tokio::test]
async fn history_continues_with_an_opaque_cursor_and_reports_a_changed_generation() {
    let (_root, store, router) = fixture().await;
    for (id, title, status) in [
        ("a", "Typing tests", "ended"),
        ("b", "Typing regression", "ended"),
        ("excluded", "Other task", "ended"),
        ("live", "Typing now", "running"),
    ] {
        store.create(document(id, title, status)).await.unwrap();
    }

    let filter =
        "?state=closed&limit=1&q=typi&harness=codex&repository=%2Ffixture%2Frepo&branch=recorded";
    let first = page(&router, filter).await;
    assert_eq!(first["rows"].as_array().unwrap().len(), 1);
    assert_eq!(first["rows"][0]["id"], "b");
    assert_eq!(first["rows"][0]["createdAt"], CREATED);
    assert_eq!(first["rows"][0]["organizationRevision"], "0");
    assert_eq!(first["hasMore"], true);
    let cursor = first["cursor"].as_str().unwrap();
    assert!(!cursor.is_empty() && cursor.len() <= 2048);
    assert!(cursor
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)));
    let next = format!("{filter}&cursor={cursor}");
    let last = page(&router, &next).await;
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    assert_eq!(last["rows"][0]["id"], "a");
    assert_eq!(last["generation"], first["generation"]);
    assert_eq!(last["hasMore"], false);
    assert!(last["cursor"].is_null());

    store
        .create(document("c", "Typing backlog", "ended"))
        .await
        .unwrap();
    let (status, body) = request(
        &router,
        &format!("/sessions/history{next}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
        "history_changed"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn history_rejects_bad_requests_and_reports_an_unavailable_store() {
    let (_root, store, router) = fixture().await;
    let oversized = format!("?cursor={}", "A".repeat(2049));
    for query in [
        "?cursor=invalid%21",
        "?cursor=",
        "?limit=101",
        "?state=active",
        &oversized,
    ] {
        let (status, body) = request(
            &router,
            &format!("/sessions/history{query}"),
            Some(TOKEN),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
            "invalid_history_query"
        );
    }
    store.close().await.unwrap();
    let (status, body) = request(&router, "/sessions/history", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
        "history_unavailable"
    );
}

#[tokio::test]
async fn history_byte_limit_still_allows_paging_to_the_last_row() {
    let (_root, store, router) = fixture().await;
    let escaped = "\u{1}".repeat(2000);
    for n in 0..64 {
        let mut value = document(&format!("row-{n:02}"), "Escaped fields", "ended");
        for field in [
            "label",
            "summary",
            "repoRoot",
            "branch",
            "harnessId",
            "modelId",
        ] {
            value[field] = serde_json::json!(&escaped);
        }
        value["branch"] = serde_json::json!(&escaped[..56]);
        store.create(value).await.unwrap();
    }
    let first = page(&router, "?limit=100").await;
    let first_rows = first["rows"].as_array().unwrap();
    assert!(!first_rows.is_empty() && first_rows.len() < 64);
    assert_eq!(first["hasMore"], true);
    let cursor = first["cursor"].as_str().unwrap();
    let first_excluded = page(&router, &format!("?limit=1&cursor={cursor}")).await;
    let mut overfilled = first.clone();
    overfilled["rows"]
        .as_array_mut()
        .unwrap()
        .push(first_excluded["rows"][0].clone());
    overfilled["cursor"] = first_excluded["cursor"].clone();
    overfilled["hasMore"] = first_excluded["hasMore"].clone();
    let overfilled_bytes = serde_json::to_vec(&overfilled).unwrap().len();
    assert!(
        overfilled_bytes > PAGE_BYTES,
        "another row still fits the page ({overfilled_bytes} bytes)"
    );

    let second = page(&router, &format!("?limit=100&cursor={cursor}")).await;
    let second_rows = second["rows"].as_array().unwrap();
    assert_eq!(second["hasMore"], false);
    let ids: Vec<_> = first_rows
        .iter()
        .chain(second_rows)
        .map(|row| {
            assert!(serde_json::to_vec(row).unwrap().len() <= 8 * 1024);
            assert_eq!(row["previewTruncated"], true);
            row["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        ids,
        (0..64)
            .rev()
            .map(|n| format!("row-{n:02}"))
            .collect::<Vec<_>>()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn history_uses_the_existing_renderer_authorization_and_origin_checks() {
    let (_root, store, router) = fixture().await;
    assert_eq!(
        request(&router, "/sessions/history", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &router,
            "/sessions/history",
            Some(TOKEN),
            Some("https://example.invalid")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &router,
            "/sessions/history",
            Some(TOKEN),
            Some("http://127.0.0.1:5173")
        )
        .await
        .0,
        StatusCode::OK
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_returns_complete_metadata_for_an_off_page_archived_session() {
    let (_root, store, router) = fixture().await;
    let mut value = document("history", "Archived task", "ended");
    value["summary"] = serde_json::json!("retained detail ".repeat(700));
    value["extension"] = serde_json::json!({ "proof": "x".repeat(PAGE_BYTES) });
    value["resume"] = serde_json::json!({
        "state": "available",
        "preferredStrategy": "exact",
        "harnessSessionId": "recorded-native-id",
        "latestFallback": false,
    });
    store.create(value.clone()).await.unwrap();
    store
        .organize(
            "history".into(),
            CREATED.into(),
            "0".into(),
            "archived".into(),
        )
        .await
        .unwrap();
    store
        .create(document("recent", "Recent task", "ended"))
        .await
        .unwrap();
    store
        .organize(
            "recent".into(),
            CREATED.into(),
            "0".into(),
            "archived".into(),
        )
        .await
        .unwrap();
    let first = page(&router, "?state=archived&limit=1").await;
    assert_eq!(first["rows"].as_array().unwrap().len(), 1);
    assert_eq!(first["rows"][0]["id"], "recent");
    assert_eq!(first["hasMore"], true);

    // Encode the first letter of an ID that also names a static route.
    let (status, body) = request(&router, "/sessions/%68istory", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!((PAGE_BYTES + 1..=DETAIL_BYTES).contains(&body.len()));
    let detail: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        detail["document"],
        store.get("history".into()).await.unwrap().unwrap()
    );
    for field in [
        "id",
        "createdAt",
        "branch",
        "repoRoot",
        "summary",
        "extension",
        "resume",
    ] {
        assert_eq!(detail["document"][field], value[field]);
    }
    assert_eq!(detail["document"]["metadataRevision"], "1");
    assert_eq!(detail["organization"]["state"], "archived");
    assert_eq!(detail["organization"]["revision"], "1");
    for resource in ["worktree", "plan", "replay", "nativeResume"] {
        assert_eq!(detail["availability"][resource], "not_checked");
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_validates_exact_identity_and_distinguishes_absence_from_read_failure() {
    let (_root, store, router) = fixture().await;
    store
        .create(document("selected", "Selected task", "ended"))
        .await
        .unwrap();
    assert_eq!(
        request(&router, "/sessions/selected", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &router,
            "/sessions/selected",
            Some(TOKEN),
            Some("https://example.invalid")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let oversized = format!("/sessions/{}", "a".repeat(257));
    for path in ["/sessions/selected%2Fother", &oversized] {
        assert_eq!(
            request(&router, path, Some(TOKEN), None).await.0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
    for path in ["/sessions/SELECTED", "/sessions/unknown"] {
        let (status, body) = request(&router, path, Some(TOKEN), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
            "session_not_found"
        );
    }
    store
        .begin_delete("selected".into(), CREATED.into(), "1".into(), "0".into())
        .await
        .unwrap();
    assert_eq!(
        request(&router, "/sessions/selected", Some(TOKEN), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    store.close().await.unwrap();
    let (status, body) = request(&router, "/sessions/selected", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["reasonCode"],
        "session_detail_unavailable"
    );
}

fn test_harness_catalog() -> crate::harness::registry::HarnessCatalog {
    let builtins = crate::harness::definition::BuiltinDocument::parse(
        crate::harness::definition::EMBEDDED_BUILTINS,
    )
    .unwrap();
    let user = crate::harness::definition::HarnessUserDocument::default();
    let registry = crate::harness::registry::resolve_document(&builtins, &user).unwrap();
    Arc::new(std::sync::RwLock::new(Arc::new(registry)))
}

fn init_git_repo(path: &std::path::Path, branch: &str) -> git2::Repository {
    std::fs::create_dir_all(path).unwrap();
    let repo = git2::Repository::init(path).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    std::fs::write(path.join("README.md"), "# test\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new("README.md")).unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let commit_id = repo
        .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
        .unwrap();
    let commit = repo.find_commit(commit_id).unwrap();
    repo.branch(branch, &commit, true).unwrap();
    repo.set_head(&format!("refs/heads/{branch}")).unwrap();
    repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force()))
        .unwrap();
    drop(commit);
    drop(tree);
    repo
}

fn switch_git_branch(repo: &git2::Repository, branch: &str) {
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    repo.branch(branch, &head, true).unwrap();
    repo.set_head(&format!("refs/heads/{branch}")).unwrap();
    repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force()))
        .unwrap();
}

async fn availability_fixture(
    workspace: &std::path::Path,
    organization: Option<Arc<crate::session_archive::OrganizationStore>>,
    codex_probe: Arc<dyn Fn(&str) -> crate::codex_session_store::SavedSessionProbe + Send + Sync>,
) -> (tempfile::TempDir, Arc<SessionStore>, Router) {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SessionStore::initialize(
            root.path().to_path_buf(),
            workspace.to_string_lossy().into_owned(),
        )
        .await
        .unwrap(),
    );
    let resolver: Arc<dyn crate::session_store::DetailAvailabilityResolver> = Arc::new(
        crate::session_store::LocalDetailAvailabilityResolver::with_codex_probe(
            test_harness_catalog(),
            organization,
            codex_probe,
        ),
    );
    let state = super::session_history_handlers::DetailHandlerState {
        store: Arc::clone(&store),
        resolver,
    };
    let router = Router::new()
        .route(
            "/sessions/history",
            get(super::session_history_handlers::list_history),
        )
        .route(
            "/sessions/:id",
            get(super::session_history_handlers::get_session_detail_with_availability),
        )
        .layer(middleware::from_fn_with_state(
            ApiAccess::enforced(TOKEN.into()),
            require_api_access,
        ))
        .with_state(state);
    (root, store, router)
}

async fn get_detail(router: &Router, id: &str) -> Value {
    let (status, body) = request(router, &format!("/sessions/{id}"), Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK, "expected 200 for {id}");
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn detail_preserves_recorded_facts_separately_from_current_branch_and_worktree_drift() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let repo = init_git_repo(&repo_dir, "recorded-branch");
    let repo_str = repo_dir.to_string_lossy().into_owned();
    let binding = crate::session_location::WorktreeBinding::resolve(&repo_str, &repo_str).unwrap();

    let (_root, store, router) = availability_fixture(
        &repo_dir,
        None,
        Arc::new(|_| crate::codex_session_store::SavedSessionProbe::Missing),
    )
    .await;

    let mut meta = crate::test_support::test_session_metadata(
        "drift",
        "Worktree drift",
        &repo_str,
        "ended",
        CREATED,
        "2026-01-01T00:05:00Z",
    );
    meta.harness = "codex".into();
    meta.model = "gpt-5".into();
    meta.repo_root = Some(repo_str.clone());
    meta.branch = Some("recorded-branch".into());
    meta.worktree_binding = Some(binding.clone());
    meta.summary = Some("Finished branch work".into());
    meta.terminal_outcome = Some("ended".into());
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&meta).unwrap())
        .await
        .unwrap();

    // Switch the live checkout to a different branch.
    switch_git_branch(&repo, "current-branch");
    drop(repo);

    let detail = get_detail(&router, "drift").await;
    assert_eq!(detail["recorded"]["repository"], repo_str);
    assert_eq!(detail["recorded"]["branch"], "recorded-branch");
    assert_eq!(detail["recorded"]["worktreeRoot"], binding.root);
    assert_eq!(detail["recorded"]["harness"], "codex");
    assert_eq!(detail["recorded"]["model"], "gpt-5");
    assert_eq!(detail["recorded"]["summary"], "Finished branch work");
    assert_eq!(detail["recorded"]["outcome"], "ended");
    assert_eq!(detail["recorded"]["createdAt"], CREATED);
    assert_eq!(detail["recorded"]["lastActivityAt"], "2026-01-01T00:05:00Z");
    assert_eq!(detail["document"]["branch"], "recorded-branch");
    assert_eq!(detail["availability"]["worktree"], "available");
    assert_eq!(detail["availability"]["currentBranch"], "current-branch");

    // Delete the checkout entirely: historical record stays readable and intact.
    std::fs::remove_dir_all(&repo_dir).unwrap();
    let missing_detail = get_detail(&router, "drift").await;
    assert_eq!(missing_detail["recorded"]["branch"], "recorded-branch");
    assert_eq!(missing_detail["recorded"]["repository"], repo_str);
    assert_eq!(missing_detail["recorded"]["worktreeRoot"], binding.root);
    assert_eq!(missing_detail["availability"]["worktree"], "missing");
    assert!(missing_detail["availability"]["currentBranch"].is_null());

    // Recreate a non-git directory at the same path: worktree binding fails -> unavailable.
    std::fs::create_dir_all(&repo_dir).unwrap();
    let replaced_detail = get_detail(&router, "drift").await;
    assert_eq!(replaced_detail["recorded"]["branch"], "recorded-branch");
    assert_eq!(replaced_detail["availability"]["worktree"], "unavailable");
    assert!(replaced_detail["availability"]["currentBranch"].is_null());

    // Also verify linked-worktree common_dir mismatch: a linked worktree replaced by a separate repo.
    let main_repo_dir = temp.path().join("main-repo");
    let main_repo = init_git_repo(&main_repo_dir, "main");
    let linked_wt_dir = temp.path().join("linked-wt");
    main_repo.worktree("linked", &linked_wt_dir, None).unwrap();
    let linked_str = linked_wt_dir.to_string_lossy().into_owned();
    let main_str = main_repo_dir.to_string_lossy().into_owned();
    let linked_binding =
        crate::session_location::WorktreeBinding::resolve(&main_str, &linked_str).unwrap();
    drop(main_repo);
    let mut linked_meta = crate::test_support::test_session_metadata(
        "linked-drift",
        "Linked worktree drift",
        &main_str,
        "ended",
        CREATED,
        CREATED,
    );
    linked_meta.harness = "codex".into();
    linked_meta.cwd = linked_str.clone();
    linked_meta.repo_root = Some(main_str);
    linked_meta.branch = Some("linked".into());
    linked_meta.worktree_binding = Some(linked_binding);
    linked_meta.lifecycle = "dead".into();
    linked_meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&linked_meta).unwrap())
        .await
        .unwrap();
    // Replace the linked worktree path with an independent git repository (different common_dir).
    std::fs::remove_dir_all(&linked_wt_dir).unwrap();
    let _independent_repo = init_git_repo(&linked_wt_dir, "other-branch");
    let mismatched = get_detail(&router, "linked-drift").await;
    assert_eq!(mismatched["recorded"]["branch"], "linked");
    assert_eq!(mismatched["availability"]["worktree"], "unavailable");
    assert!(mismatched["availability"]["currentBranch"].is_null());

    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_does_not_backfill_absent_recorded_branch_from_current_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let _repo = init_git_repo(&repo_dir, "live-branch");
    let repo_str = repo_dir.to_string_lossy().into_owned();

    let (_root, store, router) = availability_fixture(
        &repo_dir,
        None,
        Arc::new(|_| crate::codex_session_store::SavedSessionProbe::Missing),
    )
    .await;

    let mut meta = crate::test_support::test_session_metadata(
        "no-branch",
        "Absent branch",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    meta.harness = "codex".into();
    meta.cwd = repo_str.clone();
    meta.repo_root = Some(repo_str.clone());
    meta.branch = None;
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&meta).unwrap())
        .await
        .unwrap();

    let detail = get_detail(&router, "no-branch").await;
    assert!(detail["recorded"]["branch"].is_null());
    assert!(detail["document"]["branch"].is_null());
    assert_eq!(detail["availability"]["worktree"], "available");
    assert_eq!(detail["availability"]["currentBranch"], "live-branch");

    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_reports_plan_and_replay_availability_without_blocking_missing_records() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let _repo = init_git_repo(&repo_dir, "main");
    let repo_str = repo_dir.to_string_lossy().into_owned();

    let plan_rel = "docs/superpowers/plans/test-plan.md";
    let plan_abs = repo_dir.join(plan_rel);
    std::fs::create_dir_all(plan_abs.parent().unwrap()).unwrap();
    std::fs::write(&plan_abs, "# Plan\n").unwrap();

    let (root, store, router) = availability_fixture(
        &repo_dir,
        None,
        Arc::new(|_| crate::codex_session_store::SavedSessionProbe::Missing),
    )
    .await;

    let events_dir = root.path().join("events");
    std::fs::create_dir_all(&events_dir).unwrap();
    let replay_file = events_dir.join("plan-replay.terminal");
    std::fs::write(&replay_file, b"hello terminal\n").unwrap();

    let mut meta = crate::test_support::test_session_metadata(
        "plan-replay",
        "Plan and replay",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    meta.harness = "codex".into();
    meta.repo_root = Some(repo_str.clone());
    meta.plan_path = Some(crate::metadata::PlanReference {
        relative_path: plan_rel.into(),
        worktree_root: None,
        source: crate::metadata::PlanSource::HookReported,
    });
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&meta).unwrap())
        .await
        .unwrap();

    let available = get_detail(&router, "plan-replay").await;
    assert_eq!(available["availability"]["plan"], "available");
    assert_eq!(available["availability"]["replay"], "available");

    // Remove plan file and empty replay file: both become missing while detail stays 200 OK.
    std::fs::remove_file(&plan_abs).unwrap();
    std::fs::write(&replay_file, b"").unwrap();
    let missing = get_detail(&router, "plan-replay").await;
    assert_eq!(missing["availability"]["plan"], "missing");
    assert_eq!(missing["availability"]["replay"], "missing");
    assert_eq!(missing["document"]["planPath"]["relativePath"], plan_rel);

    // Delete replay file entirely.
    std::fs::remove_file(&replay_file).unwrap();
    let no_replay = get_detail(&router, "plan-replay").await;
    assert_eq!(no_replay["availability"]["replay"], "missing");

    // Escaping plan path is reported as unavailable, not missing.
    let mut escaping = crate::test_support::test_session_metadata(
        "plan-escape",
        "Escaping plan",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    escaping.harness = "codex".into();
    escaping.plan_path = Some(crate::metadata::PlanReference {
        relative_path: "../outside.md".into(),
        worktree_root: None,
        source: crate::metadata::PlanSource::HookReported,
    });
    escaping.lifecycle = "dead".into();
    escaping.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&escaping).unwrap())
        .await
        .unwrap();
    let escaped = get_detail(&router, "plan-escape").await;
    assert_eq!(escaped["availability"]["plan"], "unavailable");

    // Anchored plan reference inside the session repository family: available -> missing on delete.
    let anchored_rel = "docs/superpowers/plans/anchored.md";
    let anchored_abs = repo_dir.join(anchored_rel);
    std::fs::write(&anchored_abs, "# Anchored\n").unwrap();
    let mut anchored = crate::test_support::test_session_metadata(
        "plan-anchored",
        "Anchored plan",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    anchored.harness = "codex".into();
    anchored.plan_path = Some(crate::metadata::PlanReference {
        relative_path: anchored_rel.into(),
        worktree_root: Some(repo_str.clone()),
        source: crate::metadata::PlanSource::HookReported,
    });
    anchored.lifecycle = "dead".into();
    anchored.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&anchored).unwrap())
        .await
        .unwrap();
    assert_eq!(
        get_detail(&router, "plan-anchored").await["availability"]["plan"],
        "available"
    );
    std::fs::remove_file(&anchored_abs).unwrap();
    assert_eq!(
        get_detail(&router, "plan-anchored").await["availability"]["plan"],
        "missing"
    );

    // Anchored plan pointing to an unrelated repository is unavailable, never missing.
    let foreign_repo = temp.path().join("foreign-repo");
    let _foreign = init_git_repo(&foreign_repo, "main");
    let mut foreign_plan = crate::test_support::test_session_metadata(
        "plan-foreign",
        "Foreign plan",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    foreign_plan.harness = "codex".into();
    foreign_plan.plan_path = Some(crate::metadata::PlanReference {
        relative_path: "docs/superpowers/plans/missing.md".into(),
        worktree_root: Some(foreign_repo.to_string_lossy().into_owned()),
        source: crate::metadata::PlanSource::HookReported,
    });
    foreign_plan.lifecycle = "dead".into();
    foreign_plan.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&foreign_plan).unwrap())
        .await
        .unwrap();
    assert_eq!(
        get_detail(&router, "plan-foreign").await["availability"]["plan"],
        "unavailable"
    );

    // Relative worktree_root on a plan reference is unavailable, never missing.
    let mut relative_anchor = crate::test_support::test_session_metadata(
        "plan-relative-anchor",
        "Relative anchor",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    relative_anchor.harness = "codex".into();
    relative_anchor.plan_path = Some(crate::metadata::PlanReference {
        relative_path: "docs/superpowers/plans/missing.md".into(),
        worktree_root: Some("relative/worktree".into()),
        source: crate::metadata::PlanSource::HookReported,
    });
    relative_anchor.lifecycle = "dead".into();
    relative_anchor.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&relative_anchor).unwrap())
        .await
        .unwrap();
    assert_eq!(
        get_detail(&router, "plan-relative-anchor").await["availability"]["plan"],
        "unavailable"
    );

    #[cfg(unix)]
    {
        let symlink_target = temp.path().join("outside-replay.terminal");
        std::fs::write(&symlink_target, b"outside").unwrap();
        let symlink_replay = events_dir.join("plan-replay.terminal");
        std::os::unix::fs::symlink(&symlink_target, &symlink_replay).unwrap();
        assert_eq!(
            get_detail(&router, "plan-replay").await["availability"]["replay"],
            "unavailable"
        );
    }

    // Session without a recorded plan reports plan as missing.
    let mut no_plan = crate::test_support::test_session_metadata(
        "plan-none",
        "No plan",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    no_plan.harness = "codex".into();
    no_plan.plan_path = None;
    no_plan.lifecycle = "dead".into();
    no_plan.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&no_plan).unwrap())
        .await
        .unwrap();
    let without_plan = get_detail(&router, "plan-none").await;
    assert_eq!(without_plan["availability"]["plan"], "missing");

    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_reports_native_resume_availability_matrix() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let _repo = init_git_repo(&repo_dir, "main");
    let repo_str = repo_dir.to_string_lossy().into_owned();

    let codex_dir = temp.path().join("codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let codex_db = codex_dir.join("state_5.sqlite");
    let rollout = codex_dir.join("rollout.jsonl");
    std::fs::write(&rollout, b"{}\n").unwrap();
    {
        let conn = rusqlite::Connection::open(&codex_db).unwrap();
        conn.execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
            ("codex-saved-id", rollout.to_string_lossy().as_ref()),
        )
        .unwrap();
    }
    let db_path_for_probe = codex_db.clone();
    let (_root, store, router) = availability_fixture(
        &repo_dir,
        None,
        Arc::new(move |native_id| {
            crate::codex_session_store::probe_saved_session_at(&db_path_for_probe, native_id)
        }),
    )
    .await;

    let make_session = |id: &str, harness: &str, status: &str, native_id: Option<&str>| {
        let mut meta = crate::test_support::test_session_metadata(
            id, harness, &repo_str, status, CREATED, CREATED,
        );
        meta.harness = harness.into();
        meta.repo_root = Some(repo_str.clone());
        if status == "ended" {
            meta.lifecycle = "dead".into();
            meta.lifecycle_phase = "ended".into();
        } else {
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
        }
        meta.resume = native_id.map(|nid| crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: Some(nid.into()),
            latest_fallback: false,
            last_seen_at: Some(CREATED.into()),
        });
        serde_json::to_value(meta).unwrap()
    };

    for doc in [
        make_session("codex-closed", "codex", "ended", Some("codex-saved-id")),
        make_session("codex-archived", "codex", "ended", Some("codex-saved-id")),
        make_session("codex-live", "codex", "running", Some("codex-saved-id")),
        make_session("codex-no-id", "codex", "ended", None),
        make_session(
            "claude-closed",
            "claude-code",
            "ended",
            Some("claude-native-1"),
        ),
        make_session("shell-closed", "generic-shell", "ended", Some("shell-id")),
        make_session(
            "unknown-harness",
            "nonexistent-harness",
            "ended",
            Some("some-id"),
        ),
    ] {
        store.create(doc).await.unwrap();
    }
    store
        .organize(
            "codex-archived".into(),
            CREATED.into(),
            "0".into(),
            "archived".into(),
        )
        .await
        .unwrap();

    // Codex closed with saved rollout -> available, nativeId recorded.
    let codex_ok = get_detail(&router, "codex-closed").await;
    assert_eq!(codex_ok["availability"]["nativeResume"], "available");
    assert_eq!(codex_ok["recorded"]["nativeId"], "codex-saved-id");

    // Codex archived / live -> unavailable; no native ID -> missing.
    assert_eq!(
        get_detail(&router, "codex-archived").await["availability"]["nativeResume"],
        "unavailable"
    );
    assert_eq!(
        get_detail(&router, "codex-live").await["availability"]["nativeResume"],
        "unavailable"
    );
    assert_eq!(
        get_detail(&router, "codex-no-id").await["availability"]["nativeResume"],
        "missing"
    );

    // Non-Codex exact-resume harness with saved ID -> not_checked (never falsely available).
    let claude = get_detail(&router, "claude-closed").await;
    assert_eq!(claude["availability"]["nativeResume"], "not_checked");
    assert_eq!(claude["recorded"]["nativeId"], "claude-native-1");

    // Harnesses without exact resume support -> unsupported.
    assert_eq!(
        get_detail(&router, "shell-closed").await["availability"]["nativeResume"],
        "unsupported"
    );
    assert_eq!(
        get_detail(&router, "unknown-harness").await["availability"]["nativeResume"],
        "unsupported"
    );

    // Delete Codex rollout file -> codex-closed transitions to missing while keeping recorded nativeId.
    std::fs::remove_file(&rollout).unwrap();
    let codex_missing = get_detail(&router, "codex-closed").await;
    assert_eq!(codex_missing["availability"]["nativeResume"], "missing");
    assert_eq!(codex_missing["recorded"]["nativeId"], "codex-saved-id");

    // Corrupt Codex store -> codex-closed transitions to unavailable.
    std::fs::write(&codex_db, b"corrupt-db").unwrap();
    let codex_corrupt = get_detail(&router, "codex-closed").await;
    assert_eq!(codex_corrupt["availability"]["nativeResume"], "unavailable");

    // Malformed non-blank native ID and ResumeState::Unavailable with saved ID -> unavailable.
    let mut malformed_id = make_session("codex-bad-id", "codex", "ended", Some("bad\nid"));
    malformed_id["resume"]["harnessSessionId"] = serde_json::json!("bad\nid");
    store.create(malformed_id).await.unwrap();
    assert_eq!(
        get_detail(&router, "codex-bad-id").await["availability"]["nativeResume"],
        "unavailable"
    );

    let mut unavailable_state =
        make_session("claude-unavail", "claude-code", "ended", Some("saved-id"));
    unavailable_state["resume"]["state"] = serde_json::json!("unavailable");
    store.create(unavailable_state).await.unwrap();
    assert_eq!(
        get_detail(&router, "claude-unavail").await["availability"]["nativeResume"],
        "unavailable"
    );

    store.close().await.unwrap();
}

#[tokio::test]
async fn detail_reports_removed_managed_worktree_as_missing() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let _repo = init_git_repo(&repo_dir, "managed-branch");
    let repo_str = repo_dir.to_string_lossy().into_owned();
    let org_dir = temp.path().join("session-state");
    let organization = Arc::new(crate::session_archive::OrganizationStore::new(&org_dir));
    organization
        .set_managed_worktree(
            "managed-removed",
            CREATED,
            crate::session_archive::ManagedWorktreeRecord {
                root: repo_str.clone(),
                common_dir: repo_dir.join(".git").to_string_lossy().into_owned(),
                branch: "managed-branch".into(),
                base_ref: "main".into(),
                cleanup_status: crate::session_archive::ManagedWorktreeCleanupStatus::Removed,
                cleanup_note: None,
                hook_note: None,
                managed_hook_files: vec![],
            },
        )
        .unwrap();

    let (_root, store, router) = availability_fixture(
        &repo_dir,
        Some(organization),
        Arc::new(|_| crate::codex_session_store::SavedSessionProbe::Missing),
    )
    .await;

    let mut meta = crate::test_support::test_session_metadata(
        "managed-removed",
        "Managed worktree removed",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    meta.harness = "codex".into();
    meta.repo_root = Some(repo_str.clone());
    meta.branch = Some("managed-branch".into());
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&meta).unwrap())
        .await
        .unwrap();

    let detail = get_detail(&router, "managed-removed").await;
    assert_eq!(detail["recorded"]["branch"], "managed-branch");
    assert_eq!(detail["availability"]["worktree"], "missing");
    assert!(detail["availability"]["currentBranch"].is_null());

    store.close().await.unwrap();
}

#[tokio::test]
async fn history_list_never_invokes_detail_availability_resolver() {
    struct CountingResolver(Arc<std::sync::atomic::AtomicUsize>);
    impl crate::session_store::DetailAvailabilityResolver for CountingResolver {
        fn resolve(
            &self,
            _input: &crate::session_store::DetailAvailabilityInput,
        ) -> crate::session_store::DetailAvailability {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            crate::session_store::DetailAvailability::not_checked()
        }
    }

    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SessionStore::initialize(root.path().to_path_buf(), WORKSPACE.into())
            .await
            .unwrap(),
    );
    store
        .create(document("row-1", "First session", "ended"))
        .await
        .unwrap();
    store
        .create(document("row-2", "Second session", "ended"))
        .await
        .unwrap();

    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let state = super::session_history_handlers::DetailHandlerState {
        store: Arc::clone(&store),
        resolver: Arc::new(CountingResolver(Arc::clone(&calls))),
    };
    let router = Router::new()
        .route(
            "/sessions/history",
            get(super::session_history_handlers::list_history),
        )
        .route(
            "/sessions/:id",
            get(super::session_history_handlers::get_session_detail_with_availability),
        )
        .layer(middleware::from_fn_with_state(
            ApiAccess::enforced(TOKEN.into()),
            require_api_access,
        ))
        .with_state(state);

    let listed = page(&router, "?limit=10").await;
    assert_eq!(listed["rows"].as_array().unwrap().len(), 2);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    let _ = get_detail(&router, "row-1").await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    store.close().await.unwrap();
}

#[tokio::test]
async fn legitimate_resume_and_reclose_preserves_creation_identity_and_recorded_facts() {
    let temp = tempfile::tempdir().unwrap();
    let repo_dir = temp.path().join("repo");
    let _repo = init_git_repo(&repo_dir, "feature-branch");
    let repo_str = repo_dir.to_string_lossy().into_owned();

    let (_root, store, router) = availability_fixture(
        &repo_dir,
        None,
        Arc::new(|native_id| {
            if native_id == "codex-resume-id" {
                crate::codex_session_store::SavedSessionProbe::Found
            } else {
                crate::codex_session_store::SavedSessionProbe::Missing
            }
        }),
    )
    .await;

    let resume_mem = crate::harness::ResumeMemory {
        state: crate::harness::ResumeState::Available,
        preferred_strategy: crate::harness::ResumeStrategy::Exact,
        harness_session_id: Some("codex-resume-id".into()),
        latest_fallback: false,
        last_seen_at: Some(CREATED.into()),
    };
    let mut meta = crate::test_support::test_session_metadata(
        "resumed-1",
        "Resume cycle",
        &repo_str,
        "ended",
        CREATED,
        CREATED,
    );
    meta.harness = "codex".into();
    meta.repo_root = Some(repo_str.clone());
    meta.branch = Some("feature-branch".into());
    meta.resume = Some(resume_mem.clone());
    meta.terminal_outcome = Some("ended".into());
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    store
        .create(serde_json::to_value(&meta).unwrap())
        .await
        .unwrap();

    // Helper to execute an internal mutation through SessionStore.
    let run_internal = |intent: crate::metadata::internal_mutations::InternalMutation| {
        let store = Arc::clone(&store);
        async move {
            let prepared = store
                .prepare_internal("resumed-1".into(), CREATED.into(), intent)
                .unwrap();
            let lane = prepared.lane().unwrap().lock_owned().await;
            let (ticket, request) = prepared
                .enqueue(crate::session_store::RuntimeWriteResources::new(lane, None))
                .unwrap();
            let grant = request.await.unwrap().grant().unwrap();
            grant.execute().unwrap();
            ticket.finish().await.unwrap()
        }
    };

    // Resume the session (transitions to active while preserving creation identity & recorded facts).
    run_internal(
        crate::metadata::internal_mutations::InternalMutation::Lifecycle(
            crate::metadata::lifecycle_mutations::LifecycleMutation::Transition {
                status: "running".into(),
                had_live_handle: true,
                already_ending: false,
                live_phase: Some("active".into()),
                resume: Some(resume_mem.clone()),
                resumed_from: Some("resumed-1".into()),
                timestamp: "2026-01-01T00:10:00Z".into(),
                startup_failure: None,
            },
        ),
    )
    .await;

    let live_detail = get_detail(&router, "resumed-1").await;
    assert_eq!(live_detail["document"]["id"], "resumed-1");
    assert_eq!(live_detail["document"]["createdAt"], CREATED);
    assert_eq!(live_detail["recorded"]["createdAt"], CREATED);
    assert_eq!(live_detail["recorded"]["repository"], repo_str);
    assert_eq!(live_detail["recorded"]["branch"], "feature-branch");
    assert_eq!(live_detail["recorded"]["nativeId"], "codex-resume-id");
    assert_eq!(live_detail["organization"]["state"], "active");
    assert_eq!(live_detail["availability"]["nativeResume"], "unavailable");

    // End and finalize the resumed session.
    run_internal(
        crate::metadata::internal_mutations::InternalMutation::Lifecycle(
            crate::metadata::lifecycle_mutations::LifecycleMutation::Transition {
                status: "ended".into(),
                had_live_handle: true,
                already_ending: false,
                live_phase: Some("active".into()),
                resume: None,
                resumed_from: None,
                timestamp: "2026-01-01T00:14:00Z".into(),
                startup_failure: None,
            },
        ),
    )
    .await;
    run_internal(
        crate::metadata::internal_mutations::InternalMutation::Lifecycle(
            crate::metadata::lifecycle_mutations::LifecycleMutation::Finalize {
                snapshot: crate::metadata::ObservedStatusSnapshotMetadata {
                    attention_origin: Some("process".into()),
                    value: None,
                    source: "process".into(),
                    confidence: Some(1.0),
                    observed_at: Some("2026-01-01T00:15:00Z".into()),
                },
                fallback_status: "ended".into(),
                timestamp: "2026-01-01T00:15:00Z".into(),
            },
        ),
    )
    .await;

    let closed_detail = get_detail(&router, "resumed-1").await;
    assert_eq!(closed_detail["document"]["id"], "resumed-1");
    assert_eq!(closed_detail["document"]["createdAt"], CREATED);
    assert_eq!(closed_detail["recorded"]["createdAt"], CREATED);
    assert_eq!(
        closed_detail["recorded"]["lastActivityAt"],
        "2026-01-01T00:15:00Z"
    );
    assert_eq!(closed_detail["recorded"]["repository"], repo_str);
    assert_eq!(closed_detail["recorded"]["branch"], "feature-branch");
    assert_eq!(closed_detail["recorded"]["outcome"], "ended");
    assert_eq!(closed_detail["recorded"]["nativeId"], "codex-resume-id");
    assert_eq!(closed_detail["organization"]["state"], "closed");
    assert_eq!(closed_detail["availability"]["nativeResume"], "available");

    store.close().await.unwrap();
}
