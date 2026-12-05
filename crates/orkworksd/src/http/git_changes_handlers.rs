//! Session-scoped authenticated Git inspection; no caller-supplied filesystem paths.
use crate::{
    git_changes::{self, Comparison},
    AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use std::sync::{atomic::Ordering, Arc};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CaptureQuery {
    comparison: Comparison,
    base_ref: Option<String>,
    commit_oid: Option<String>,
}
fn failure(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(super::ErrorResponse {
            error: message.into(),
        }),
    )
        .into_response()
}
use crate::session_location::subject;
enum Operation {
    Bases,
    Capture(CaptureQuery),
    File(String, String),
}
async fn request(
    state: Arc<AppState>,
    id: String,
    headers: HeaderMap,
    operation: Operation,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return failure(status, "Desktop authorization required.");
    }
    let (store, busy) = {
        let cache = state.git_context_cache.lock().unwrap();
        (cache.changes.clone(), cache.changes_busy.clone())
    };
    let capturing = matches!(operation, Operation::Capture(_));
    if capturing
        && busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Inspection busy; retry shortly.",
        );
    }
    struct Admission(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Admission {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    let permit = capturing.then(|| Admission(busy));
    tokio::task::spawn_blocking(move||{
        let _permit=permit;
        let (root,source)=match subject(&state,&id){Ok(r)=>r,Err(e)=>return failure(StatusCode::NOT_FOUND,e)};
        let result:Result<serde_json::Value,String>=(||{
            match operation{
                Operation::Bases=>serde_json::to_value(git_changes::bases(&root)?).map_err(|e|e.to_string()),
                Operation::Capture(q)=>{
                    let mut capture=git_changes::capture_commit(&root,q.comparison,q.base_ref.as_deref(),q.commit_oid.as_deref())?;capture.session_id=id.clone();capture.git_context_source=Some(source);
                    let value=serde_json::to_value(&capture).map_err(|e|e.to_string())?;
                    store.lock().unwrap().insert(capture);Ok(value)
                }
                Operation::File(snapshot,file)=>{
                    let store=store.lock().unwrap();let c=store.find(&id,&root,&snapshot)?;
                    let f=c.files.iter().find(|f|f.id==file).ok_or("File unavailable; refresh.")?;
                    Ok(serde_json::json!({"snapshotId":snapshot,"fileId":file,"patch":c.patches.get(&file).cloned().unwrap_or_default(),"notice":f.notice}))
                }
            }
        })();
        // Workspace adoption replaces the store Arc: even A→B→A invalidates prior requests.
        if !source_still_current(&state, &store, || {
            subject(&state, &id).ok() == Some((root.clone(), source))
        }) {
            return failure(StatusCode::CONFLICT, "Inspection source changed; refresh.");
        }
        match result{Ok(value)=>Json(value).into_response(),Err(e)=>failure(StatusCode::UNPROCESSABLE_ENTITY,e)}
    }).await.unwrap_or_else(|_|failure(StatusCode::INTERNAL_SERVER_ERROR,"Inspection failed; retry."))
}

fn source_still_current(
    state: &AppState,
    store: &Arc<std::sync::Mutex<git_changes::CaptureStore>>,
    check_subject: impl FnOnce() -> bool,
) -> bool {
    let same_store = Arc::ptr_eq(store, &state.git_context_cache.lock().unwrap().changes);
    same_store && check_subject()
}
pub(crate) async fn get_bases(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    request(state, id, headers, Operation::Bases).await
}
pub(crate) async fn get_changes(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<CaptureQuery>,
) -> Response {
    request(state, id, headers, Operation::Capture(q)).await
}
pub(crate) async fn get_file(
    State(state): State<Arc<AppState>>,
    Path((id, snapshot, file)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    request(state, id, headers, Operation::File(snapshot, file)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn authenticated_router_binds_captures_to_current_registered_session_and_generation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-qb", "main"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(git.status.success());
        let repo = git2::Repository::open(&root).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        let tree = repo
            .find_tree(repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
        let feature = tmp.path().join("feature");
        repo.worktree("feature", &feature, None).unwrap();
        std::fs::write(feature.join("new.txt"), "new content\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(tmp.path());
        let mut meta = crate::test_support::test_session_metadata(
            "git-subject",
            "Subject",
            &root.display().to_string(),
            "ended",
            "2026-10-24T00:00:00Z",
            "2026-10-24T00:00:00Z",
        );
        meta.cwd = root.display().to_string();
        meta.worktree_binding = Some(
            crate::session_location::WorktreeBinding::resolve(&meta.cwd, feature.to_str().unwrap())
                .unwrap(),
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let _token = crate::test_support::open_plan_token::set("git-reader-test-token").await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = crate::build_router(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        struct Server(tokio::task::JoinHandle<()>);
        impl Drop for Server {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _server = Server(server);
        let client = reqwest::Client::new();
        let url = format!("http://{addr}/sessions/git-subject/git-changes?comparison=uncommitted");
        assert_eq!(
            client
                .get(&url)
                .header("x-orkworks-open-plan-token", "wrong")
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        let response = client
            .get(&url)
            .header("x-orkworks-open-plan-token", "git-reader-test-token")
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["sessionId"], "git-subject");
        assert_eq!(
            body["worktree"],
            feature.canonicalize().unwrap().to_str().unwrap()
        );
        assert_eq!(body["branch"], "feature");
        assert_eq!(body["files"][0]["path"], "new.txt");
        let snapshot = body["snapshotId"].as_str().unwrap();
        let file = body["files"][0]["id"].as_str().unwrap();
        let patch_url =
            format!("http://{addr}/sessions/git-subject/git-changes/{snapshot}/files/{file}");
        let patch: serde_json::Value = client
            .get(&patch_url)
            .header("x-orkworks-open-plan-token", "git-reader-test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(patch["patch"].as_str().unwrap().contains("+new content"));
        // Hold the actual admitted blocking worker at its first subject read.
        // Dropping its caller must not release the current generation's permit.
        let busy = state.git_context_cache.lock().unwrap().changes_busy.clone();
        let (held_tx, held_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let hold_state = state.clone();
        let holder = tokio::task::spawn_blocking(move || {
            let _guard = hold_state.workspace.lock().unwrap();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(std::time::Duration::from_secs(10));
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), held_rx)
            .await
            .unwrap()
            .unwrap();
        let request_state = state.clone();
        let caller = tokio::spawn(async move {
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-orkworks-open-plan-token",
                "git-reader-test-token".parse().unwrap(),
            );
            get_changes(
                State(request_state),
                Path("git-subject".into()),
                headers,
                Query(CaptureQuery {
                    comparison: Comparison::Uncommitted,
                    base_ref: None,
                    commit_oid: None,
                }),
            )
            .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !busy.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("capture admitted");
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(
            busy.load(Ordering::Acquire),
            "caller cancellation is not worker cancellation"
        );
        assert_eq!(
            client
                .get(&url)
                .header("x-orkworks-open-plan-token", "git-reader-test-token")
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::TOO_MANY_REQUESTS
        );
        release_tx.send(()).unwrap();
        holder.await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while busy.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("worker releases the admission permit");
        let refreshed = client
            .get(&url)
            .header("x-orkworks-open-plan-token", "git-reader-test-token")
            .send()
            .await
            .unwrap();
        assert!(
            refreshed.status().is_success(),
            "explicit refresh after worker release"
        );
        let refreshed: serde_json::Value = refreshed.json().await.unwrap();
        assert_eq!(refreshed["files"][0]["path"], "new.txt");
        state.git_context_cache.lock().unwrap().clear();
        assert_eq!(
            client
                .get(&patch_url)
                .header("x-orkworks-open-plan-token", "git-reader-test-token")
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session("git-subject")
                .unwrap()
                .cwd,
            meta.cwd
        );
    }
    #[tokio::test]
    async fn unauthenticated_requests_cannot_read_git_and_invalid_sessions_cannot_select_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(tmp.path());
        let response = get_bases(
            State(state.clone()),
            Path("unknown".into()),
            HeaderMap::new(),
        )
        .await;
        assert!([StatusCode::UNAUTHORIZED, StatusCode::SERVICE_UNAVAILABLE]
            .contains(&response.status()));
        assert!(subject(&state, "../../outside").is_err());
        assert!(subject(&state, "unknown").is_err());
    }

    #[tokio::test]
    async fn authenticated_router_serves_bounded_branch_commits_and_rejects_foreign_commit_oids() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-qb", "main"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let repo = git2::Repository::open(&root).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        let empty_tree = repo
            .find_tree(repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        let main_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "base", &empty_tree, &[])
            .unwrap();
        let feature = tmp.path().join("feature");
        repo.worktree("feature", &feature, None).unwrap();
        let feature_repo = git2::Repository::open(&feature).unwrap();
        std::fs::write(feature.join("a.txt"), "commit-one\n").unwrap();
        let mut idx = feature_repo.index().unwrap();
        idx.add_path(std::path::Path::new("a.txt")).unwrap();
        let t1 = feature_repo.find_tree(idx.write_tree().unwrap()).unwrap();
        let parent = feature_repo.find_commit(main_oid).unwrap();
        let c1_oid = feature_repo
            .commit(Some("HEAD"), &sig, &sig, "first commit", &t1, &[&parent])
            .unwrap();
        std::fs::write(feature.join("a.txt"), "UNCOMMITTED\n").unwrap();

        let state = crate::test_support::test_app_state_with_workspace(tmp.path());
        let mut meta = crate::test_support::test_session_metadata(
            "git-commit-subject",
            "Subject",
            &root.display().to_string(),
            "ended",
            "2026-10-24T00:00:00Z",
            "2026-10-24T00:00:00Z",
        );
        meta.cwd = root.display().to_string();
        meta.worktree_binding = Some(
            crate::session_location::WorktreeBinding::resolve(&meta.cwd, feature.to_str().unwrap())
                .unwrap(),
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let _token = crate::test_support::open_plan_token::set("git-commit-test-token").await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = crate::build_router(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        struct Server(tokio::task::JoinHandle<()>);
        impl Drop for Server {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _server = Server(server);
        let client = reqwest::Client::new();

        // Single-commit request for c1 returns only committed c1 diff and excludes uncommitted edit.
        let commit_url = format!(
            "http://{addr}/sessions/git-commit-subject/git-changes?comparison=branch&baseRef=refs%2Fheads%2Fmain&commitOid={c1_oid}"
        );
        let body: serde_json::Value = client
            .get(&commit_url)
            .header("x-orkworks-open-plan-token", "git-commit-test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["commitOid"], c1_oid.to_string());
        assert_eq!(body["commitKind"], "ordinary");
        assert_eq!(body["commits"].as_array().unwrap().len(), 1);
        let snap = body["snapshotId"].as_str().unwrap();
        let file = body["files"][0]["id"].as_str().unwrap();
        let patch: serde_json::Value = client
            .get(format!(
                "http://{addr}/sessions/git-commit-subject/git-changes/{snap}/files/{file}"
            ))
            .header("x-orkworks-open-plan-token", "git-commit-test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(patch["patch"].as_str().unwrap().contains("+commit-one"));
        assert!(!patch["patch"].as_str().unwrap().contains("UNCOMMITTED"));

        // Requesting main_oid (outside merge-base..HEAD) is rejected with 422.
        let bad_url = format!(
            "http://{addr}/sessions/git-commit-subject/git-changes?comparison=branch&baseRef=refs%2Fheads%2Fmain&commitOid={main_oid}"
        );
        assert_eq!(
            client
                .get(&bad_url)
                .header("x-orkworks-open-plan-token", "git-commit-test-token")
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[test]
    fn source_still_current_releases_git_context_cache_before_checking_subject() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(tmp.path());
        let store = Arc::clone(&state.git_context_cache.lock().unwrap().changes);
        assert!(
            source_still_current(&state, &store, || {
                state.git_context_cache.try_lock().is_ok()
            }),
            "git_context_cache lock must be released before checking session subject (which locks workspace)"
        );
    }
}
