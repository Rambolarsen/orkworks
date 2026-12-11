//! Session-scoped authenticated Git inspection; no caller-supplied filesystem paths.
use crate::{
    git_changes::{self, Comparison},
    git_changes_owner::{
        OperationWitness, OwnerError, SharedOwner, Started, SubjectWitness, WorkerPermit,
    },
    session_location::subject_witness,
    AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use uuid::Uuid;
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
#[cfg(test)]
use crate::session_location::subject;
enum Operation {
    Bases,
    Capture(CaptureQuery),
    File(String, String),
}
fn owner_failure(error: OwnerError) -> Response {
    match error {
        OwnerError::Busy => failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Inspection busy; retry shortly.",
        ),
        OwnerError::Stale => failure(StatusCode::CONFLICT, "Inspection source changed; refresh."),
        OwnerError::Unavailable => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Inspection unavailable; managed worktree cleanup remains unconfirmed.",
        ),
    }
}

fn ordinary_capture(
    owner: &SharedOwner,
    scope: &SubjectWitness,
    query: &CaptureQuery,
) -> (
    Result<git_changes::Capture, String>,
    Option<git_changes::ExactHead>,
) {
    #[cfg(windows)]
    if query.comparison == Comparison::Uncommitted
        && query.base_ref.is_none()
        && query.commit_oid.is_none()
    {
        let controlled_start = {
            let owner = owner.lock().unwrap();
            owner
                .extended_enabled()
                .then(|| owner.ordinary_capture_start())
        };
        if let Some(start) = controlled_start {
            let controlled = git_changes::capture_controlled(
                &scope.root,
                start,
                git_changes::CaptureMode::Ordinary,
            );
            #[cfg(test)]
            {
                owner.lock().unwrap().fixture_normal_diagnostics = Some(controlled.diagnostics);
            }
            return (
                controlled.result,
                controlled.head.filter(|_| controlled.time_stop),
            );
        }
    }
    #[cfg(not(windows))]
    let _ = owner;
    (
        git_changes::capture_commit(
            &scope.root,
            query.comparison,
            query.base_ref.as_deref(),
            query.commit_oid.as_deref(),
        ),
        None,
    )
}

fn eligibility_body(receipt: Uuid) -> serde_json::Value {
    serde_json::json!({
        "reason": "timeBudget",
        "budgetSeconds": git_changes::EXTENDED_BUDGET.as_secs(),
        "receipt": receipt.to_string(),
    })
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
    let owner = state.git_changes_owner();
    // Request generation and reservation share a short in-memory cutoff.
    // Never wait on source-owner locks on the async request thread.
    let (generation, permit) = {
        let mut guard = owner.lock().unwrap();
        let generation = guard.generation();
        let permit = if matches!(operation, Operation::Capture(_)) {
            match guard.reserve_normal(&id, Instant::now()) {
                Ok(id) => Some(WorkerPermit {
                    id,
                    owner: owner.clone(),
                }),
                Err(error) => return owner_failure(error),
            }
        } else {
            None
        };
        (generation, permit)
    };
    tokio::task::spawn_blocking(move || {
        if !state.with_git_changes_fence(&owner, |owner| owner.generation() == generation) {
            return owner_failure(OwnerError::Stale);
        }
        let scope = match subject_witness(&state, &id) {
            Ok(scope) => scope,
            Err(error) => return failure(StatusCode::NOT_FOUND, error),
        };
        match operation {
            Operation::Bases => {
                let result = git_changes::bases(&scope.root);
                if !source_still_current(&state, &owner, generation, || {
                    subject_witness(&state, &id).ok().as_ref() == Some(&scope)
                }) {
                    return owner_failure(OwnerError::Stale);
                }
                match result {
                    Ok(bases) => Json(bases).into_response(),
                    Err(error) => failure(StatusCode::UNPROCESSABLE_ENTITY, error),
                }
            }
            Operation::Capture(q) => {
                let permit = permit.expect("capture admission");
                if let Err(error) = state.with_git_changes_fence(&owner, |owner| {
                    owner.bind_normal(permit.id, scope.clone())
                }) {
                    return owner_failure(error);
                }
                let (result, eligibility) = ordinary_capture(&owner, &scope, &q);
                let result = result.map(|mut capture| {
                    capture.session_id = id.clone();
                    capture.git_context_source = Some(scope.authority.source());
                    capture
                });
                let value = match &result {
                    Ok(capture) => serde_json::to_value(capture).map_err(|error| error.to_string()),
                    Err(error) => Err(error.clone()),
                };
                let checked = match subject_witness(&state, &id) {
                    Ok(checked) if checked == scope => checked,
                    _ => return owner_failure(OwnerError::Stale),
                };
                #[cfg(windows)]
                let eligibility = eligibility.filter(|expected| {
                    git_changes::current_exact_head(&checked.root).ok().as_ref() == Some(expected)
                });
                let capture = result.ok().filter(|_| value.is_ok());
                let receipt = match state.with_git_changes_fence(&owner, |owner| {
                    owner.finish_normal(permit.id, &checked, capture, eligibility, Instant::now())
                }) {
                    Ok(receipt) => receipt,
                    Err(error) => return owner_failure(error),
                };
                match value {
                    Ok(mut value) => {
                        if let Some(receipt) = receipt {
                            value["extendedEligibility"] = eligibility_body(receipt);
                        }
                        crate::taskmaster::brain_analysis::spawn_background_on_git_head_change(
                            state.clone(),
                        );
                        Json(value).into_response()
                    }
                    Err(error) => {
                        if let Some(receipt) = receipt {
                            (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                                "error": error, "extendedEligibility": eligibility_body(receipt),
                            }))).into_response()
                        } else {
                            failure(StatusCode::UNPROCESSABLE_ENTITY, error)
                        }
                    }
                }
            }
            Operation::File(snapshot, file) => {
                if owner
                    .lock()
                    .unwrap()
                    .snapshot_scope(&id, &snapshot, Instant::now())
                    .as_ref()
                    != Some(&scope)
                {
                    return failure(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "Inspection expired or source changed; refresh.",
                    );
                }
                let checked = match subject_witness(&state, &id) {
                    Ok(checked) if checked == scope => checked,
                    _ => return owner_failure(OwnerError::Stale),
                };
                state.with_git_changes_fence(&owner, |owner| {
                    if owner.generation() != generation {
                        return owner_failure(OwnerError::Stale);
                    }
                    let capture = match owner.snapshot(&checked, &snapshot, Instant::now()) {
                        Ok(capture) => capture,
                        Err(_) => {
                            return failure(
                                StatusCode::UNPROCESSABLE_ENTITY,
                                "Inspection expired or source changed; refresh.",
                            )
                        }
                    };
                    let Some(entry) = capture.files.iter().find(|entry| entry.id == file) else {
                        return failure(
                            StatusCode::UNPROCESSABLE_ENTITY,
                            "File unavailable; refresh.",
                        );
                    };
                    Json(serde_json::json!({
                        "snapshotId": snapshot, "fileId": file,
                        "patch": capture.patches.get(&file).cloned().unwrap_or_default(),
                        "notice": entry.notice,
                    }))
                    .into_response()
                })
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Inspection failed; retry.",
        )
    })
}

fn source_still_current(
    state: &AppState,
    owner: &SharedOwner,
    generation: u64,
    check_subject: impl FnOnce() -> bool,
) -> bool {
    let same_generation = owner.lock().unwrap().generation() == generation;
    same_generation
        && check_subject()
        && state.with_git_changes_fence(owner, |owner| owner.generation() == generation)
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtendedStart {
    receipt: String,
}

fn opaque_id(raw: &str) -> Option<Uuid> {
    (raw.len() == 36)
        .then(|| Uuid::parse_str(raw).ok())
        .flatten()
        .filter(|id| id.to_string() == raw)
}

fn dormant_extended() -> Response {
    failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "Extended inspection is unavailable.",
    )
}

fn spawn_lease_supervisor(
    owner: SharedOwner,
    id: Uuid,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) {
    tokio::spawn(async move {
        loop {
            if cancel.load(Ordering::Acquire)
                || !owner.lock().unwrap().expire_lease(id, Instant::now())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
}

fn native_operation_witness(state: &AppState, session_id: &str) -> Option<OperationWitness> {
    #[cfg(windows)]
    {
        let subject = subject_witness(state, session_id).ok()?;
        let head = git_changes::current_exact_head(&subject.root).ok()?;
        Some(OperationWitness { subject, head })
    }
    #[cfg(not(windows))]
    {
        let _ = (state, session_id);
        None
    }
}

fn run_extended_worker(
    state: Arc<AppState>,
    owner: SharedOwner,
    started: Started,
    permit: WorkerPermit,
) {
    let _permit = permit; // retained through native work, cleanup and publication
    #[cfg(windows)]
    {
        let scope = &started.witness.subject;
        let stopped = || {
            started.cancel.load(Ordering::Acquire)
                || started.admission.elapsed() >= git_changes::EXTENDED_BUDGET
        };
        let finish_empty = || {
            state.with_git_changes_fence(&owner, |owner| {
                owner.finish_extended(started.id, None, None, Instant::now())
            })
        };
        if stopped() {
            finish_empty();
            return;
        }
        // The worker is the sole native preflight, after admission/clock.
        // Scope/root/ref authority is verified again by the actual capture
        // before it retrieves comparison content.
        let actual = subject_witness(&state, &scope.session_id).ok();
        if actual.as_ref() != Some(scope) {
            state.with_git_changes_fence(&owner, |owner| {
                owner.invalidate_operation(&scope.session_id, started.id);
                owner.finish_extended(started.id, None, None, Instant::now());
            });
            return;
        }
        if stopped() {
            finish_empty();
            return;
        }
        let mode = git_changes::CaptureMode::Extended {
            expected: started.witness.head.clone(),
            cancel: started.cancel.clone(),
        };
        #[cfg(test)]
        let controlled = {
            let visit = owner.lock().unwrap().take_fixture_visit();
            git_changes::capture_controlled_with_visit(&scope.root, started.admission, mode, visit)
        };
        #[cfg(not(test))]
        let controlled = git_changes::capture_controlled(&scope.root, started.admission, mode);
        #[cfg(test)]
        {
            owner.lock().unwrap().fixture_extended_diagnostics = Some(controlled.diagnostics);
        }
        // No content can be published on a cancelled, failed or unverified
        // capture; a no-content terminal is separately validated on observation.
        let Ok(mut capture) = controlled.result else {
            finish_empty();
            return;
        };
        if started.cancel.load(Ordering::Acquire) {
            finish_empty();
            return;
        }
        capture.session_id = scope.session_id.clone();
        capture.git_context_source = Some(scope.authority.source());
        let checked = native_operation_witness(&state, &scope.session_id);
        state.with_git_changes_fence(&owner, |owner| {
            if checked.as_ref() != Some(&started.witness) {
                owner.invalidate_operation(&scope.session_id, started.id);
            }
            owner.finish_extended(started.id, checked.as_ref(), Some(capture), Instant::now());
        });
    }
    #[cfg(not(windows))]
    let _ = (state, owner, started);
}

pub(crate) async fn start_extended(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return failure(status, "Desktop authorization required.");
    }
    let owner = state.git_changes_owner();
    if !owner.lock().unwrap().extended_enabled() {
        return dormant_extended();
    }
    let Ok(request) = serde_json::from_slice::<ExtendedStart>(&body) else {
        return failure(
            StatusCode::BAD_REQUEST,
            "Invalid extended inspection request.",
        );
    };
    let Some(receipt) = opaque_id(&request.receipt) else {
        return failure(
            StatusCode::BAD_REQUEST,
            "Invalid extended inspection receipt.",
        );
    };
    let started = {
        let mut owner = owner.lock().unwrap();
        match owner.start_extended(&session_id, receipt, Instant::now()) {
            Ok(started) => started,
            Err(error) => return owner_failure(error),
        }
    };
    let id = started.id;
    let permit = WorkerPermit {
        id,
        owner: owner.clone(),
    };
    spawn_lease_supervisor(owner.clone(), id, started.cancel.clone());
    tokio::task::spawn_blocking(move || run_extended_worker(state, owner, started, permit));
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "operationId": id.to_string() })),
    )
        .into_response()
}

async fn extended_action(
    state: Arc<AppState>,
    session_id: String,
    operation_id: String,
    headers: HeaderMap,
    cancel: bool,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return failure(status, "Desktop authorization required.");
    }
    let owner = state.git_changes_owner();
    let Some(id) = opaque_id(&operation_id) else {
        return failure(
            StatusCode::BAD_REQUEST,
            "Invalid extended inspection operation ID.",
        );
    };
    let expected = {
        let mut owner = owner.lock().unwrap();
        if !owner.extended_enabled() {
            return dormant_extended();
        }
        let Some(expected) = owner.operation_scope(&session_id, id, Instant::now()) else {
            return owner_failure(OwnerError::Stale);
        };
        if cancel {
            owner.request_cancel(&session_id, id);
        }
        expected
    };
    tokio::task::spawn_blocking(move || {
        let checked = native_operation_witness(&state, &session_id);
        state.with_git_changes_fence(&owner, |owner| {
            if checked.as_ref() != Some(&expected) {
                owner.invalidate_operation(&session_id, id);
                return owner_failure(OwnerError::Stale);
            }
            let checked = checked.as_ref().expect("validated exact witness");
            let now = Instant::now();
            let view = if cancel {
                owner.cancel(&session_id, id, checked, now)
            } else {
                owner.observe(&session_id, id, checked, now)
            };
            let view = match view {
                Ok(view) => view,
                Err(error) => return owner_failure(error),
            };
            let mut body = serde_json::to_value(&view).expect("bounded operation view");
            if let Some(snapshot) = &view.snapshot_id {
                match owner.snapshot(&checked.subject, snapshot, now) {
                    Ok(capture) => match serde_json::to_value(capture) {
                        Ok(capture) => body["capture"] = capture,
                        Err(_) => {
                            return failure(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Inspection unavailable; refresh.",
                            )
                        }
                    },
                    Err(error) => return owner_failure(error),
                }
            }
            Json(body).into_response()
        })
    })
    .await
    .unwrap_or_else(|_| {
        failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Inspection unavailable; refresh.",
        )
    })
}

pub(crate) async fn observe_extended(
    State(state): State<Arc<AppState>>,
    Path((session_id, operation_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    extended_action(state, session_id, operation_id, headers, false).await
}

pub(crate) async fn cancel_extended(
    State(state): State<Arc<AppState>>,
    Path((session_id, operation_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    extended_action(state, session_id, operation_id, headers, true).await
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
        // Reserve the stable owner slot and invalidate the workspace cache
        // while its worker remains occupied. New ordinary capture must be busy.
        let owner = state
            .git_context_cache
            .lock()
            .unwrap()
            .changes_owner
            .clone();
        let occupied = owner
            .lock()
            .unwrap()
            .reserve_normal("git-subject", std::time::Instant::now())
            .unwrap();
        state.git_context_cache.lock().unwrap().clear();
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
        owner
            .lock()
            .unwrap()
            .abandon(occupied, std::time::Instant::now());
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
        let owner = state.git_changes_owner();
        let generation = owner.lock().unwrap().generation();
        assert!(
            source_still_current(&state, &owner, generation, || {
                state.git_context_cache.try_lock().is_ok() && owner.try_lock().is_ok()
            }),
            "owner/cache lock must be released before checking session subject (which locks workspace)"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn authenticated_extended_fixture_uses_typed_one_use_receipt_and_old_shape() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        let repo = git2::Repository::init(&root).unwrap();
        repo.set_head("refs/heads/main").unwrap();
        std::fs::write(root.join("a.txt"), "old\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(std::path::Path::new("a.txt")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        let oid = repo
            .commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
        std::fs::write(root.join("a.txt"), "new\n").unwrap();

        let state = crate::test_support::test_app_state_with_workspace(tmp.path());
        let id = "extended-subject";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Subject",
            &root.display().to_string(),
            "ended",
            "2026-10-24T00:00:00Z",
            "2026-10-24T00:00:00Z",
        );
        meta.cwd = root.display().to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let _token = crate::test_support::open_plan_token::set("extended-reader-test").await;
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
        let base = format!("http://{addr}/sessions/{id}/git-changes");
        let start_url = format!("{base}/extended");
        let normal_url = format!("{base}?comparison=uncommitted");
        let token = "extended-reader-test";
        let header = "x-orkworks-open-plan-token";
        let fake_receipt = uuid::Uuid::new_v4().to_string();
        let post = |receipt: &str| {
            client
                .post(&start_url)
                .header(header, token)
                .json(&serde_json::json!({"receipt":receipt}))
        };
        let response = client
            .get(&normal_url)
            .header(header, token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let normal: serde_json::Value = response.json().await.unwrap();
        assert_eq!(normal["files"][0]["path"], "a.txt");
        assert!(normal.get("extendedEligibility").is_none());
        assert_eq!(
            post(&fake_receipt).send().await.unwrap().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            client
                .post(&start_url)
                .header(header, "wrong")
                .json(&serde_json::json!({"receipt":fake_receipt}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        state
            .git_changes_owner()
            .lock()
            .unwrap()
            .enable_extended_fixture(Duration::from_secs(6));

        async fn receipt(client: &reqwest::Client, url: &str, token: &str) -> String {
            let response = client
                .get(url)
                .header("x-orkworks-open-plan-token", token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let body: serde_json::Value = response.json().await.unwrap();
            assert!(body["error"].is_string(), "legacy error shape retained");
            assert_eq!(body["extendedEligibility"]["reason"], "timeBudget");
            assert_eq!(body["extendedEligibility"]["budgetSeconds"], 60);
            body["extendedEligibility"]["receipt"]
                .as_str()
                .unwrap()
                .to_owned()
        }
        let eligible = receipt(&client, &normal_url, token).await;
        assert_eq!(
            client
                .post(&start_url)
                .header(header, token)
                .json(&serde_json::json!({"receipt":eligible,"duration":60}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let response = post(&eligible).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let start: serde_json::Value = response.json().await.unwrap();
        let operation_id = start["operationId"].as_str().unwrap();
        let operation_url = format!("{start_url}/{operation_id}");
        let observed = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let response = client
                    .get(&operation_url)
                    .header(header, token)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let view: serde_json::Value = response.json().await.unwrap();
                if view["status"] != "running" && view["status"] != "cancelling" {
                    break view;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(observed["status"], "complete");
        assert_eq!(observed["capture"]["files"][0]["path"], "a.txt");
        let capture = &observed["capture"];
        assert_eq!(capture["partial"], false);
        let patch_url = format!(
            "{base}/{}/files/{}",
            capture["snapshotId"].as_str().unwrap(),
            capture["files"][0]["id"].as_str().unwrap()
        );
        let patch: serde_json::Value = client
            .get(patch_url)
            .header(header, token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(patch["patch"].as_str().unwrap().contains("+new"));
        let foreign = format!("http://{addr}/sessions/other/git-changes/extended/{operation_id}");
        assert_eq!(
            client
                .get(foreign)
                .header(header, token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            client
                .delete(&operation_url)
                .header(header, "wrong")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let cancelled: serde_json::Value = client
            .delete(&operation_url)
            .header(header, token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            cancelled["status"], "complete",
            "cancel after publication returns the actual outcome"
        );
        assert_eq!(
            post(&eligible).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );

        // Real native visit is paused in the fixture. Explicit cancel must
        // request stop while the single worker remains occupied until cleanup.
        let eligible = receipt(&client, &normal_url, token).await;
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        state
            .git_changes_owner()
            .lock()
            .unwrap()
            .set_fixture_visit(Box::new(move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
            }));
        let response = post(&eligible).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let start: serde_json::Value = response.json().await.unwrap();
        let cancel_url = format!("{start_url}/{}", start["operationId"].as_str().unwrap());
        tokio::time::timeout(Duration::from_secs(10), entered_rx)
            .await
            .unwrap()
            .unwrap();
        let response = client
            .delete(&cancel_url)
            .header(header, token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let view: serde_json::Value = response.json().await.unwrap();
        assert_eq!(view["status"], "cancelling");
        assert_eq!(
            client
                .get(&normal_url)
                .header(header, token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        release_tx.send(()).unwrap();
        let terminal = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let view: serde_json::Value = client
                    .get(&cancel_url)
                    .header(header, token)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if view["status"] != "cancelling" {
                    break view;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(terminal["status"], "cancelled");
        assert!(terminal.get("capture").is_none());

        let stale = receipt(&client, &normal_url, token).await;
        repo.branch("alternate", &repo.find_commit(oid).unwrap(), false)
            .unwrap();
        repo.set_head("refs/heads/alternate").unwrap();
        let response = post(&stale).send().await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::ACCEPTED,
            "admission is in-memory; worker validates native scope"
        );
        let start: serde_json::Value = response.json().await.unwrap();
        let stale_url = format!("{start_url}/{}", start["operationId"].as_str().unwrap());
        assert_eq!(
            client
                .get(stale_url)
                .header(header, token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let response = client
                    .get(&normal_url)
                    .header(header, token)
                    .send()
                    .await
                    .unwrap();
                if response.status() != StatusCode::TOO_MANY_REQUESTS {
                    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        state
            .git_changes_owner()
            .lock()
            .unwrap()
            .enable_extended_fixture(Duration::ZERO);
        std::fs::write(
            root.join("large.txt"),
            vec![b'x'; git_changes::INPUT_LIMIT + 1],
        )
        .unwrap();
        let response = client
            .get(&normal_url)
            .header(header, token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let partial: serde_json::Value = response.json().await.unwrap();
        assert_eq!(partial["partial"], true);
        assert!(
            partial.get("extendedEligibility").is_none(),
            "non-time partial must not grant eligibility"
        );
    }

    #[tokio::test]
    async fn independent_lease_supervisor_stops_lost_start_without_status_request() {
        use crate::git_changes_owner::{GitChangesOwner, LocationAuthority};
        let owner: SharedOwner = Arc::new(std::sync::Mutex::new(GitChangesOwner::default()));
        let admission = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
        let subject = SubjectWitness {
            session_id: "s".into(),
            created_at: "incarnation".into(),
            root: "fixture".into(),
            authority: LocationAuthority::Launch("fixture".into()),
        };
        let started = {
            let mut owner = owner.lock().unwrap();
            let normal = owner.reserve_normal("s", admission).unwrap();
            owner.bind_normal(normal, subject.clone()).unwrap();
            let receipt = owner
                .finish_normal(
                    normal,
                    &subject,
                    None,
                    Some(git_changes::ExactHead {
                        symbolic: Some("refs/heads/main".into()),
                        oid: None,
                    }),
                    admission,
                )
                .unwrap()
                .unwrap();
            owner.start_extended("s", receipt, admission).unwrap()
        };
        spawn_lease_supervisor(owner.clone(), started.id, started.cancel.clone());
        tokio::time::timeout(Duration::from_secs(2), async {
            while !started.cancel.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            owner
                .lock()
                .unwrap()
                .reserve_normal("other", Instant::now()),
            Err(OwnerError::Busy)
        );
        owner.lock().unwrap().abandon(started.id, Instant::now());
    }
}
