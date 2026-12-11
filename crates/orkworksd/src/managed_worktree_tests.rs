use super::*;
use crate::http::session_handlers::{
    create_session, get_workspace_git_branches, remove_managed_worktree, session_action,
    CreateSessionRequest, RemoveManagedWorktreeRequest,
};
use crate::metadata::agent_patch::{AgentPatchEnvelope, AgentPatchError};
use crate::runtime::terminal_runtime::should_forward_terminal_env;
use crate::session_application::session_actions::{SessionAction, SessionActionRequest};
use crate::session_application::{SessionApplication, SessionError, WorktreeMode};
use crate::session_archive::{ManagedWorktreeCleanupStatus, SessionState};
use crate::session_projection::SessionProjection;
use crate::test_support::{
    open_plan_token, test_app_state_with_workspace, test_session_info, test_session_metadata,
};
use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    Json,
};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn init_repo(dir: &Path) -> git2::Oid {
    let repo = git2::Repository::init(dir).unwrap();
    let mut config = repo.config().unwrap();
    config.set_str("user.name", "OrkWorks Test").unwrap();
    config
        .set_str("user.email", "test@example.invalid")
        .unwrap();
    // Isolate test repos from any host-level `~/.config/git/ignore` cached by libgit2.
    let empty_excludes = repo.path().join("empty-excludes");
    fs::write(&empty_excludes, "").unwrap();
    config
        .set_str("core.excludesFile", &empty_excludes.to_string_lossy())
        .unwrap();
    fs::write(dir.join("README.md"), "# Managed worktree integration\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
    let oid = repo
        .commit(Some("refs/heads/main"), &sig, &sig, "initial", &tree, &[])
        .unwrap();
    repo.set_head("refs/heads/main").unwrap();
    oid
}

fn assert_fixture_worktree(root: &Path, worktree: &Path) {
    // The record stores the Git CLI representation (not Windows verbatim paths).
    let managed_root = git_cli_path(&fs::canonicalize(root.join(".orkworks/worktrees")).unwrap());
    assert!(worktree != managed_root && worktree.starts_with(&managed_root));
}

fn missing_fixture_program(root: &Path, name: &str) -> String {
    let path = root.join(name);
    assert!(!path.exists());
    path.to_string_lossy().into_owned()
}

fn desktop_headers(token: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-orkworks-open-plan-token",
        HeaderValue::from_str(token).unwrap(),
    );
    headers
}

#[test]
fn env_filter_strips_managed_worktree_markers_case_insensitively() {
    assert!(!should_forward_terminal_env("ORKWORKS_MANAGED_WORKTREE"));
    assert!(!should_forward_terminal_env("orkworks_managed_worktree"));
    assert!(!should_forward_terminal_env(
        "OrkWorks_Managed_Worktree_Root"
    ));
    assert!(!should_forward_terminal_env(
        "ORKWORKS_MANAGED_WORKTREE_ROOT"
    ));
    assert!(should_forward_terminal_env("PATH"));
}

#[tokio::test]
async fn create_session_requires_desktop_token_for_new_worktree_and_rolls_back_on_spawn_failure() {
    let Some(tmp) = isolated_managed_fixture_root(
        "create_session_requires_desktop_token_for_new_worktree_and_rolls_back_on_spawn_failure",
        true,
    )
    .await
    else {
        return;
    };
    let _token = open_plan_token::set("desktop-wt-token").await;
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    init_repo(&workspace);

    let state = test_app_state_with_workspace(&workspace);
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            document
                .overrides
                .entry("generic-shell".into())
                .or_default()
                .launch = Some(crate::harness::definition::LaunchPatch {
                kind: Some("command-template".into()),
                command: Some(missing_fixture_program(&tmp, "nonexistent-shell")),
                args: Some(vec![]),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();

    // 1) Branch endpoint reports eligible with defaultRef = "main".
    let branches_resp = get_workspace_git_branches(State(state.clone())).await;
    assert_eq!(branches_resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(branches_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let branches_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(branches_json["eligible"], true);
    assert_eq!(branches_json["defaultRef"], "main");

    // 2) Missing desktop token -> 401 UNAUTHORIZED without creating any worktree.
    let unauthorized = create_session(
        State(state.clone()),
        HeaderMap::new(),
        Json(CreateSessionRequest {
            expected_workspace_path: Some(workspace.display().to_string()),
            harness_id: Some("generic-shell".into()),
            worktree_mode: Some(WorktreeMode::New),
            base_ref: Some("main".into()),
            ..Default::default()
        }),
    )
    .await;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

    // 3) Invalid baseRef with desktop token -> 400 BAD_REQUEST before creating session.
    let bad_ref = create_session(
        State(state.clone()),
        desktop_headers("desktop-wt-token"),
        Json(CreateSessionRequest {
            expected_workspace_path: Some(workspace.display().to_string()),
            harness_id: Some("generic-shell".into()),
            worktree_mode: Some(WorktreeMode::New),
            base_ref: Some("does-not-exist".into()),
            ..Default::default()
        }),
    )
    .await;
    assert_eq!(bad_ref.status(), StatusCode::BAD_REQUEST);

    // 4) Async spawn failure rolls back the unused worktree AND unused branch ref!
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            let patch = document.overrides.entry("opencode".into()).or_default();
            patch.launch = Some(crate::harness::definition::LaunchPatch {
                command: Some(missing_fixture_program(&tmp, "nonexistent-opencode")),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();

    let created = create_session(
        State(state.clone()),
        desktop_headers("desktop-wt-token"),
        Json(CreateSessionRequest {
            expected_workspace_path: Some(workspace.display().to_string()),
            harness_id: Some("opencode".into()),
            initial_prompt: Some("Test async rollback".into()),
            worktree_mode: Some(WorktreeMode::New),
            base_ref: Some("main".into()),
            ..Default::default()
        }),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["status"], "creating");
    let session_id = json["id"].as_str().unwrap().to_owned();
    let wt_root = PathBuf::from(json["managedWorktree"]["root"].as_str().unwrap());
    assert_fixture_worktree(&tmp, &wt_root);
    let wt_branch = json["managedWorktree"]["branch"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(wt_branch.starts_with("orkworks/test-async-rollback-"));
    assert_eq!(json["cwd"].as_str().unwrap(), wt_root.to_string_lossy());
    assert_eq!(
        json["worktreeBinding"]["root"].as_str().unwrap(),
        wt_root.to_string_lossy()
    );

    // Wait for async spawn failure + rollback to transition managedWorktree to `removed`.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let projected = match SessionProjection::new(state.clone()).list() {
                Ok(rows) => rows,
                Err(error) if error.is_transient_location_change() => {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    continue;
                }
                Err(error) => panic!("unexpected projection error: {error}"),
            };
            if let Some(row) = projected.iter().find(|s| s.id == session_id) {
                if row.status == "error"
                    && row
                        .organization
                        .managed_worktree
                        .as_ref()
                        .is_some_and(|w| w.cleanup_status == ManagedWorktreeCleanupStatus::Removed)
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("spawn failure should roll back managed worktree to removed");

    assert!(!wt_root.exists(), "rolled-back worktree must be removed");
    let repo = git2::Repository::open(&workspace).unwrap();
    assert!(
        repo.find_branch(&wt_branch, git2::BranchType::Local)
            .is_err(),
        "unused rollback branch at base_oid must be deleted"
    );
}

#[tokio::test]
async fn active_managed_worktree_pins_worktree_binding_against_agent_patches() {
    let Some(tmp) = isolated_managed_fixture_root(
        "active_managed_worktree_pins_worktree_binding_against_agent_patches",
        true,
    )
    .await
    else {
        return;
    };
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    init_repo(&workspace);

    let provisioned = provision_managed_worktree(&workspace, "main", Some("pinned"))
        .await
        .unwrap();
    assert_fixture_worktree(&tmp, Path::new(&provisioned.record.root));
    let state = test_app_state_with_workspace(&workspace);
    let mut meta = test_session_metadata(
        "pinned-session",
        "Pinned",
        &provisioned.record.root,
        "running",
        "2026-11-28T00:00:00Z",
        "2026-11-28T00:00:00Z",
    );
    meta.lifecycle = "alive".into();
    meta.lifecycle_phase = "active".into();
    meta.worktree_binding = Some(crate::session_location::WorktreeBinding {
        root: provisioned.record.root.clone(),
        common_dir: provisioned.record.common_dir.clone(),
    });

    {
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&meta);
        ws.metadata
            .organization
            .set_managed_worktree(&meta.id, &meta.created_at, provisioned.record.clone())
            .unwrap();

        let rev = ws
            .metadata
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap()
            .revision;

        // Clearing worktreeBinding is rejected with Conflict.
        let clear_patch: AgentPatchEnvelope = serde_json::from_value(json!({
            "metadataRevision": "0",
            "patch": { "agentMetadata": { "worktreePath": null } }
        }))
        .unwrap();
        assert!(matches!(
            ws.metadata
                .validate_agent_patch(&meta.id, &rev, &clear_patch.patch),
            Err(AgentPatchError::Conflict)
        ));
        assert!(matches!(
            ws.metadata
                .apply_agent_patch(&meta.id, &rev, &clear_patch.patch),
            Err(AgentPatchError::Conflict)
        ));

        // Overwriting worktreeBinding to primary checkout is also rejected with Conflict.
        let overwrite_patch: AgentPatchEnvelope = serde_json::from_value(json!({
            "metadataRevision": "0",
            "patch": { "agentMetadata": { "worktreePath": workspace.to_string_lossy() } }
        }))
        .unwrap();
        assert!(matches!(
            ws.metadata
                .apply_agent_patch(&meta.id, &rev, &overwrite_patch.patch),
            Err(AgentPatchError::Conflict)
        ));

        // Unrelated agent metadata updates (summary) still succeed.
        let summary_patch: AgentPatchEnvelope = serde_json::from_value(json!({
            "metadataRevision": "0",
            "patch": { "agentMetadata": { "summary": "Still writable" } }
        }))
        .unwrap();
        let updated = ws
            .metadata
            .apply_agent_patch(&meta.id, &rev, &summary_patch.patch)
            .unwrap();
        assert_eq!(updated.metadata.summary.as_deref(), Some("Still writable"));
    }
}

#[tokio::test]
async fn archive_retry_and_post_removal_resume_changes_and_review_fail_closed() {
    let Some(tmp) = isolated_managed_fixture_root(
        "archive_retry_and_post_removal_resume_changes_and_review_fail_closed",
        true,
    )
    .await
    else {
        return;
    };
    let _token = open_plan_token::set("desktop-retry-token").await;
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    init_repo(&workspace);

    let provisioned = provision_managed_worktree(&workspace, "main", Some("dirty-archive"))
        .await
        .unwrap();
    let wt_root = PathBuf::from(&provisioned.record.root);
    assert_fixture_worktree(&tmp, &wt_root);
    // Make worktree dirty with an untracked file.
    fs::write(wt_root.join("wip.txt"), "uncommitted\n").unwrap();

    let state = test_app_state_with_workspace(&workspace);
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            document.overrides.entry("codex".into()).or_default().launch =
                Some(crate::harness::definition::LaunchPatch {
                    command: Some(missing_fixture_program(&tmp, "nonexistent-codex")),
                    ..Default::default()
                });
            Ok(())
        })
        .unwrap();
    let mut meta = test_session_metadata(
        "managed-1",
        "Managed 1",
        &provisioned.record.root,
        "ended",
        "2026-11-01T00:00:00Z",
        "2026-11-01T00:00:00Z",
    );
    meta.harness = "codex".into();
    meta.worktree_binding = Some(crate::session_location::WorktreeBinding {
        root: provisioned.record.root.clone(),
        common_dir: provisioned.record.common_dir.clone(),
    });
    meta.resume = Some(crate::harness::ResumeMemory {
        state: crate::harness::ResumeState::Available,
        preferred_strategy: crate::harness::ResumeStrategy::LatestCwd,
        harness_session_id: None,
        latest_fallback: true,
        last_seen_at: Some("2026-11-01T00:00:00Z".into()),
    });
    {
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&meta);
        ws.metadata
            .organization
            .set_managed_worktree(&meta.id, &meta.created_at, provisioned.record.clone())
            .unwrap();
    }

    // 1) Archive while dirty -> Archived + retained_dirty + worktree intact on disk.
    let token = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "managed-1")
        .unwrap()
        .organization
        .session_action_token
        .unwrap();
    let archive_resp = session_action(
        State(state.clone()),
        AxumPath("managed-1".into()),
        Json(SessionActionRequest {
            action: SessionAction::Archive,
            token,
        }),
    )
    .await;
    assert_eq!(archive_resp.status(), StatusCode::OK);
    assert!(wt_root.is_dir(), "dirty worktree must remain intact");

    let row = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "managed-1")
        .unwrap();
    assert_eq!(row.organization.session_state, Some(SessionState::Archived));
    let wt_proj = row.organization.managed_worktree.as_ref().unwrap();
    assert_eq!(
        wt_proj.cleanup_status,
        ManagedWorktreeCleanupStatus::RetainedDirty
    );
    assert!(wt_proj.cleanup_note.is_some());

    // 2) Stage 2 retention must NOT delete this archived session while retained_dirty!
    {
        let mut cfg = state.retention_config.write().await;
        cfg.applied = true;
        cfg.auto_archive_after_days = 7;
        cfg.delete_archived_after_days = 1;
    }
    crate::runtime::retention::retention_cleanup_once(
        &state,
        chrono::Utc::now() + chrono::Duration::days(60),
    )
    .await;
    assert!(SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .iter()
        .any(|s| s.id == "managed-1"));

    // 3) Retry endpoint rejects missing desktop token with 401.
    let retry_token = row.organization.session_action_token.clone().unwrap();
    let unauth = remove_managed_worktree(
        State(state.clone()),
        AxumPath("managed-1".into()),
        HeaderMap::new(),
        Json(RemoveManagedWorktreeRequest {
            token: retry_token.clone(),
        }),
    )
    .await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 4) Clean up the dirty file, then retry via desktop-authorized endpoint -> Removed!
    fs::remove_file(wt_root.join("wip.txt")).unwrap();
    let retried = remove_managed_worktree(
        State(state.clone()),
        AxumPath("managed-1".into()),
        desktop_headers("desktop-retry-token"),
        Json(RemoveManagedWorktreeRequest { token: retry_token }),
    )
    .await;
    assert_eq!(retried.status(), StatusCode::OK);
    assert!(!wt_root.exists(), "clean worktree must be removed on retry");
    let repo = git2::Repository::open(&workspace).unwrap();
    assert!(
        repo.find_branch(&provisioned.record.branch, git2::BranchType::Local)
            .is_ok(),
        "archive/retry cleanup must preserve the Git branch"
    );

    // 5) Restore to Closed -> Resume, Changes, and Review MUST all fail closed naming the branch!
    let restore_token = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "managed-1")
        .unwrap()
        .organization
        .session_action_token
        .unwrap();
    let restored = session_action(
        State(state.clone()),
        AxumPath("managed-1".into()),
        Json(SessionActionRequest {
            action: SessionAction::Restore,
            token: restore_token,
        }),
    )
    .await;
    assert_eq!(restored.status(), StatusCode::OK);

    let resume_err = SessionApplication::new(state.clone())
        .resume_session(
            "managed-1",
            Some(crate::harness::ResumeStrategy::LatestCwd),
            None,
        )
        .await
        .unwrap_err();
    match resume_err {
        SessionError::ConflictOwned(msg) => {
            assert!(
                msg.contains(&provisioned.record.branch),
                "resume refusal should name preserved branch: {msg}"
            );
        }
        other => panic!("expected ConflictOwned for removed worktree resume, got {other:?}"),
    }

    let changes_err = crate::session_location::subject(&state, "managed-1").unwrap_err();
    assert!(
        changes_err.contains(&provisioned.record.branch),
        "changes/review subject refusal should name preserved branch: {changes_err}"
    );
}

#[tokio::test]
async fn delete_removes_clean_worktree_and_preserves_dirty_worktree_with_structured_notice() {
    let Some(tmp) = isolated_managed_fixture_root(
        "delete_removes_clean_worktree_and_preserves_dirty_worktree_with_structured_notice",
        true,
    )
    .await
    else {
        return;
    };
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    init_repo(&workspace);

    let state = test_app_state_with_workspace(&workspace);

    // Case A: Clean managed worktree -> removed before deleting session, empty 200 OK.
    let clean = provision_managed_worktree(&workspace, "main", Some("clean-del"))
        .await
        .unwrap();
    let clean_root = PathBuf::from(&clean.record.root);
    assert_fixture_worktree(&tmp, &clean_root);
    let clean_meta = test_session_metadata(
        "del-clean",
        "Clean Delete",
        &clean.record.root,
        "ended",
        "2026-11-01T00:00:00Z",
        "2026-11-01T00:00:00Z",
    );
    {
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&clean_meta);
        ws.metadata
            .organization
            .set_managed_worktree(&clean_meta.id, &clean_meta.created_at, clean.record.clone())
            .unwrap();
    }
    let clean_token = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "del-clean")
        .unwrap()
        .organization
        .session_action_token
        .unwrap();
    let clean_resp = session_action(
        State(state.clone()),
        AxumPath("del-clean".into()),
        Json(SessionActionRequest {
            action: SessionAction::Delete,
            token: clean_token,
        }),
    )
    .await;
    assert_eq!(clean_resp.status(), StatusCode::OK);
    let clean_body = axum::body::to_bytes(clean_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(clean_body.is_empty());
    assert!(!clean_root.exists());

    // Case B: Dirty managed worktree -> session deleted, worktree preserved on disk,
    // response returns { preservedWorktreePath, reason }!
    let dirty = provision_managed_worktree(&workspace, "main", Some("dirty-del"))
        .await
        .unwrap();
    let dirty_root = PathBuf::from(&dirty.record.root);
    assert_fixture_worktree(&tmp, &dirty_root);
    fs::write(dirty_root.join(".env.local"), "TOKEN=secret\n").unwrap();
    let dirty_meta = test_session_metadata(
        "del-dirty",
        "Dirty Delete",
        &dirty.record.root,
        "ended",
        "2026-11-01T00:00:00Z",
        "2026-11-01T00:00:00Z",
    );
    {
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&dirty_meta);
        ws.metadata
            .organization
            .set_managed_worktree(&dirty_meta.id, &dirty_meta.created_at, dirty.record.clone())
            .unwrap();
    }
    let dirty_token = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "del-dirty")
        .unwrap()
        .organization
        .session_action_token
        .unwrap();
    let dirty_resp = session_action(
        State(state.clone()),
        AxumPath("del-dirty".into()),
        Json(SessionActionRequest {
            action: SessionAction::Delete,
            token: dirty_token,
        }),
    )
    .await;
    assert_eq!(dirty_resp.status(), StatusCode::OK);
    let dirty_body = axum::body::to_bytes(dirty_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let notice: serde_json::Value = serde_json::from_slice(&dirty_body).unwrap();
    assert_eq!(notice["preservedWorktreePath"], dirty.record.root);
    assert!(notice["reason"].as_str().is_some_and(|r| !r.is_empty()));
    assert!(
        dirty_root.join(".env.local").is_file(),
        "dirty worktree must remain untouched on disk"
    );
    assert!(
        !SessionProjection::new(state.clone())
            .list()
            .unwrap()
            .iter()
            .any(|s| s.id == "del-dirty"),
        "session record must be deleted"
    );
}

#[tokio::test]
async fn archive_and_auto_archive_refuse_cleanup_while_another_live_session_uses_worktree() {
    let Some(tmp) = isolated_managed_fixture_root(
        "archive_and_auto_archive_refuse_cleanup_while_another_live_session_uses_worktree",
        true,
    )
    .await
    else {
        return;
    };
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    init_repo(&workspace);

    let prov = provision_managed_worktree(&workspace, "main", Some("shared-wt"))
        .await
        .unwrap();
    let wt_root = PathBuf::from(&prov.record.root);
    assert_fixture_worktree(&tmp, &wt_root);

    let state = test_app_state_with_workspace(&workspace);
    let closed_meta = test_session_metadata(
        "owner-closed",
        "Owner Closed",
        &prov.record.root,
        "ended",
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    {
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&closed_meta);
        ws.metadata
            .organization
            .set_managed_worktree(
                &closed_meta.id,
                &closed_meta.created_at,
                prov.record.clone(),
            )
            .unwrap();
    }
    // Insert another live session running inside the same managed worktree.
    let (kill_tx, _) = tokio::sync::watch::channel(false);
    state.sessions.lock().unwrap().insert(
        "peer-live".into(),
        crate::SessionHandle {
            info: test_session_info(
                "peer-live",
                "Peer Live",
                &prov.record.root,
                "running",
                "2026-11-28T00:00:00Z",
            ),
            active_work_hook: false,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime: crate::runtime::session_runtime::SessionRuntime::detached_test(),
            terminal_attached: false,
            resume_in_progress: false,
            capacity: Default::default(),
        },
    );

    // Trigger Stage 1A auto-archive -> must archive, set removal_failed, and KEEP worktree!
    {
        let mut cfg = state.retention_config.write().await;
        cfg.applied = true;
        cfg.auto_archive_after_days = 7;
        cfg.delete_archived_after_days = 30;
    }
    crate::runtime::retention::retention_cleanup_once(&state, chrono::Utc::now()).await;

    assert!(
        wt_root.is_dir(),
        "worktree used by another live session must not be removed"
    );
    let row = SessionProjection::new(state.clone())
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "owner-closed")
        .unwrap();
    assert_eq!(row.organization.session_state, Some(SessionState::Archived));
    assert_eq!(
        row.organization
            .managed_worktree
            .as_ref()
            .unwrap()
            .cleanup_status,
        ManagedWorktreeCleanupStatus::RemovalFailed
    );
}

#[tokio::test]
async fn degraded_worktree_hooks_disable_active_work_hook_for_pty_fallback() {
    let Some(tmp) = isolated_managed_fixture_root(
        "degraded_worktree_hooks_disable_active_work_hook_for_pty_fallback",
        true,
    )
    .await
    else {
        return;
    };
    let _token = open_plan_token::set("desktop-degraded-hook-token").await;
    let workspace = tmp.as_path().join("repo");
    fs::create_dir_all(&workspace).unwrap();
    let initial_oid = init_repo(&workspace);

    // Add `.gitignore` on `main` and create `no-ignore` pointing to the initial commit.
    {
        let repo = git2::Repository::open(&workspace).unwrap();
        let initial_commit = repo.find_commit(initial_oid).unwrap();
        repo.branch("no-ignore", &initial_commit, false).unwrap();
        fs::write(
            workspace.join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".gitignore")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        repo.commit(
            Some("refs/heads/main"),
            &sig,
            &sig,
            "ignore claude settings",
            &tree,
            &[&initial_commit],
        )
        .unwrap();
    }

    // Install Claude Code hook in parent workspace using the exact reporter
    // assets that `create_session_workflow` validates against.
    let assets = crate::harness_integration_application::reporter_assets().unwrap();
    let parent_ctx = crate::harness::integration::IntegrationContext {
        workspace: &workspace,
        workspace_metadata: None,
        orkworks_root: &tmp.as_path().join(".orkworks"),
        enabled: true,
        detected_tool: None,
        reporter_assets: &assets,
    };
    integration_handler(&crate::harness::definition::IntegrationBinding::Claude)
        .install(&parent_ctx)
        .unwrap();

    let state = test_app_state_with_workspace(&workspace);
    SessionApplication::new(state.clone())
        .set_active_harnesses(vec!["claude-code".into()])
        .unwrap();
    // Point claude-code at a benign command so we can inspect the created SessionHandle.
    state
        .harness_store
        .mutate(&state.harness_catalog, |document| {
            let patch = document.overrides.entry("claude-code".into()).or_default();
            patch.launch = Some(crate::harness::definition::LaunchPatch {
                command: Some(missing_fixture_program(&tmp, "nonexistent-claude")),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();

    let created = create_session(
        State(state.clone()),
        desktop_headers("desktop-degraded-hook-token"),
        Json(CreateSessionRequest {
            expected_workspace_path: Some(workspace.display().to_string()),
            harness_id: Some("claude-code".into()),
            initial_prompt: Some("Check fallback".into()),
            worktree_mode: Some(WorktreeMode::New),
            base_ref: Some("refs/heads/no-ignore".into()),
            ..Default::default()
        }),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(created.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let session_id = json["id"].as_str().unwrap().to_owned();
    assert_fixture_worktree(
        &tmp,
        Path::new(json["managedWorktree"]["root"].as_str().unwrap()),
    );
    assert!(
        json["managedWorktree"]["hookNote"]
            .as_str()
            .is_some_and(|n| n.contains("not gitignored")),
        "expected degraded hookNote, got {json}"
    );
    let active_work_hook = state
        .sessions
        .lock()
        .unwrap()
        .get(&session_id)
        .map(|h| h.active_work_hook);
    assert_eq!(
        active_work_hook,
        Some(false),
        "degraded worktree hooks must disable active_work_hook so PTY fallback works"
    );
}
