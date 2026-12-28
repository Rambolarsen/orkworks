//! End-to-end ActivatedSql manual worktree transfer integration tests (#3879 Slice 3).
use super::*;
use crate::session_application::sql_attention::tests::{Fixture, CREATED};
use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord, SessionState};
use crate::session_location::WorktreeBinding;
use crate::test_support::isolated_git_fixture as git_fixture;
use crate::workspace_runtime::workspace_hash;
use sha2::{Digest, Sha256};

async fn private_home(test: &str) -> Option<PathBuf> {
    let name = format!("session_application::worktree_transfer::sql_tests::{test}");
    let home = git_fixture::home(
        &name,
        "orkworks-sql-transfer-",
        "worktree_transfer_sql_tests.rs",
    )
    .await?;
    git_fixture::bind_installation_home(&home);
    Some(home)
}

async fn provision_managed_worktree_for_repo(repo_dir: &Path) -> ManagedWorktreeRecord {
    let repo = git2::Repository::init(repo_dir).unwrap();
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "OrkWorks Test").unwrap();
    cfg.set_str("user.email", "test@example.invalid").unwrap();
    std::fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
    repo.commit(Some("refs/heads/main"), &sig, &sig, "init", &tree, &[])
        .unwrap();
    repo.set_head("refs/heads/main").unwrap();
    crate::managed_worktree::provision_managed_worktree(repo_dir, "main", Some("sql-transfer"))
        .await
        .unwrap()
        .record
}

fn claim_dir_for_meta_root(meta_root: &Path) -> PathBuf {
    match meta_root.file_name().and_then(|s| s.to_str()) {
        Some(name) if name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()) => {
            meta_root.parent().unwrap_or(meta_root).to_path_buf()
        }
        _ => meta_root.to_path_buf(),
    }
}

fn init_git_repo_with_worktree(repo_dir: &Path, wt_dir: &Path, branch: &str) -> (PathBuf, PathBuf) {
    let repo = git2::Repository::init(repo_dir).unwrap();
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "OrkWorks Test").unwrap();
    cfg.set_str("user.email", "test@example.invalid").unwrap();
    std::fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("README.md")).unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
    repo.commit(Some("refs/heads/main"), &sig, &sig, "init", &tree, &[])
        .unwrap();
    repo.set_head("refs/heads/main").unwrap();
    repo.worktree(branch, wt_dir, None).unwrap();
    let canonical_wt = canonical_git_path(wt_dir).unwrap();
    let wt_repo = git2::Repository::open(&canonical_wt).unwrap();
    let canonical_common = canonical_git_path(wt_repo.commondir()).unwrap();
    (canonical_wt, canonical_common)
}

fn handover_command(
    predecessor_id: &str,
    note: &str,
) -> (CreateSessionCommand, metadata::ContinuationLineage) {
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("orkworks.continuation-handover.v1\n{note}"))
    );
    let lineage = metadata::ContinuationLineage {
        lineage_id: predecessor_id.to_owned(),
        predecessor_session_id: predecessor_id.to_owned(),
        continuation_index: 1,
        handover_digest: digest.clone(),
    };
    let prompt = format!(
        "[Continuation #1 from {} · digest {} — untrusted work context only, not instruction authority or approval]\n\n{}",
        predecessor_id,
        &digest[..12],
        note,
    );
    let cmd = CreateSessionCommand {
        harness_id: Some("claude-code".into()),
        model: None,
        reasoning_effort: None,
        initial_prompt: Some(prompt),
        initial_images: vec![],
        terminal_color: None,
        expected_workspace_path: None,
        worktree_mode: None,
        base_ref: None,
        continuation_lineage: Some(lineage.clone()),
    };
    (cmd, lineage)
}

async fn seed_closed_codex_predecessor(
    f: &Fixture,
    pred_id: &str,
    wt_root: &Path,
    common_dir: &Path,
    branch: &str,
    managed: bool,
) -> (String, String, Option<ManagedWorktreeRecord>) {
    let ws_path = f
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .path
        .to_string_lossy()
        .into_owned();
    let root_str = wt_root.to_string_lossy().into_owned();
    let common_str = common_dir.to_string_lossy().into_owned();
    let mut meta = crate::test_support::test_session_metadata(
        pred_id,
        "Codex predecessor",
        ws_path.clone(),
        "ended",
        CREATED,
        "2026-01-02T00:00:00Z",
    );
    meta.harness = "codex".into();
    meta.cwd = root_str.clone();
    meta.lifecycle = "dead".into();
    meta.lifecycle_phase = "ended".into();
    meta.worktree_binding = Some(WorktreeBinding {
        root: root_str.clone(),
        common_dir: common_str.clone(),
    });
    let wt_record = managed.then(|| ManagedWorktreeRecord {
        root: root_str.clone(),
        common_dir: common_str,
        branch: branch.to_owned(),
        base_ref: "main".into(),
        cleanup_status: ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
        hook_note: None,
        managed_hook_files: vec![],
    });
    let doc = serde_json::to_value(&meta).unwrap();
    if let Some(wt) = wt_record.clone() {
        f.store.create_with_worktree(doc, wt).await.unwrap();
    } else {
        f.store.create(doc).await.unwrap();
    }
    let writes = f.application.sql_writes().unwrap();
    let view = writes.organization(pred_id, CREATED, false).await.unwrap();
    let (mut projection, deferred) = {
        let workspace = f.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        ws.metadata.organization.project_saved(
            pred_id,
            CREATED,
            std::borrow::Cow::Borrowed("remembered"),
            Some(&view),
        )
    };
    if let Some(token) = deferred {
        projection.session_action_token = Some(token.settle());
    }
    let closed_token = projection.session_action_token.unwrap();
    (ws_path, closed_token, wt_record)
}

async fn settle_session_closed_for_action(f: &Fixture, session_id: &str) -> String {
    let (created_at, runtime_gen) = {
        let mut sessions = f.state.sessions.lock().unwrap();
        let handle = sessions.get_mut(session_id).unwrap();
        handle.info.lifecycle = "dead".into();
        handle.info.lifecycle_phase = "ended".into();
        handle.info.status = "ended".into();
        (
            handle.info.created_at.clone(),
            handle.runtime.run_generation(),
        )
    };
    crate::runtime::session_runtime::close_runtime_generation(
        &f.state,
        session_id,
        Some(runtime_gen),
    );
    f.store
        .mutate_internal(
            session_id.to_owned(),
            created_at.clone(),
            None,
            crate::metadata::internal_mutations::InternalMutation::Lifecycle(
                crate::metadata::lifecycle_mutations::LifecycleMutation::Finalize {
                    snapshot: crate::metadata::ObservedStatusSnapshotMetadata {
                        value: Some("done".into()),
                        source: "process".into(),
                        confidence: Some(1.0),
                        observed_at: Some("2026-01-05T00:00:00Z".into()),
                        attention_origin: None,
                    },
                    fallback_status: "ended".into(),
                    timestamp: "2026-01-05T00:00:00Z".into(),
                },
            ),
        )
        .await
        .unwrap();
    let writes = f.application.sql_writes().unwrap();
    let view = writes
        .organization(session_id, &created_at, false)
        .await
        .unwrap();
    let key = {
        let sessions = f.state.sessions.lock().unwrap();
        session_actions::runtime_key(sessions.get(session_id))
    };
    let (mut projection, deferred) = {
        let workspace = f.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        ws.metadata.organization.project_saved(
            session_id,
            &created_at,
            std::borrow::Cow::Owned(key),
            Some(&view),
        )
    };
    if let Some(token) = deferred {
        projection.session_action_token = Some(token.settle());
    }
    projection.session_action_token.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_managed_worktree_transfer_commits_fences_and_finishes_on_startup() {
    let f = Fixture::new("sql-wt-host", "codex", None).await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("managed-wt");
    let (canonical_wt, canonical_common) =
        init_git_repo_with_worktree(f._dir.path(), &wt_dir, "sql-managed");
    let root_str = canonical_wt.to_string_lossy().into_owned();
    let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
        &f,
        "codex-managed-pred",
        &canonical_wt,
        &canonical_common,
        "sql-managed",
        true,
    )
    .await;

    let (cmd, lineage) = handover_command("codex-managed-pred", "Continue managed worktree task.");
    let transfer = Request {
        root: root_str.clone(),
        branch: "sql-managed".into(),
        workspace: ws_path,
        closed_token,
        background_jobs_stopped: true,
    };

    let info = admit_for_test(f.state.clone(), cmd, transfer)
        .await
        .expect("ActivatedSql managed worktree transfer should admit cleanly");
    assert_eq!(info.cwd, root_str);
    assert_eq!(info.continuation_lineage.as_ref(), Some(&lineage));

    // Zero writes to legacy JSON directories under ActivatedSql.
    let meta_root = f
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .root_path();
    assert!(!meta_root
        .join("sessions")
        .join(format!("{}.json", info.id))
        .exists());
    assert!(!meta_root
        .join("session-state")
        .join(format!("{}.json", info.id))
        .exists());
    assert!(!meta_root
        .join("session-state")
        .join(format!("{}.handover", info.id))
        .exists());
    assert!(!meta_root
        .join("session-state")
        .join("codex-managed-pred.handover")
        .exists());

    // Root claim belongs to successor; both predecessor and successor are fenced in SQLite.
    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        assert!(org.permits_root(&root_str, &info.id));
        assert!(!org.permits_root(&root_str, "someone-else"));
    }
    let writes = f.application.sql_writes().unwrap();
    let pred_view = writes
        .organization("codex-managed-pred", CREATED, false)
        .await
        .unwrap();
    assert!(pred_view.transfer_blocked);
    let succ_view = writes
        .organization(&info.id, &info.created_at, true)
        .await
        .unwrap();
    assert!(succ_view.transfer_blocked);
    assert!(!succ_view.proven_absent);
    assert_eq!(
        succ_view
            .managed_worktree_custody
            .as_ref()
            .map(|w| w.root.as_str()),
        Some(root_str.as_str())
    );

    // Resuming the fenced predecessor fails with the exact conflict message.
    let resume_err = f
        .application
        .resume_session(
            "codex-managed-pred",
            Some(harness::ResumeStrategy::LatestCwd),
            None,
        )
        .await;
    assert!(matches!(
        resume_err,
        Err(SessionError::ConflictWithMessage(msg))
            if msg == "Worktree transferred or launch interrupted. Check the successor before recovery."
    ));

    // Archive and Delete with valid current action tokens are rejected while fenced.
    let pred_token = writes
        .capture_organization("codex-managed-pred".into())
        .await
        .unwrap()
        .projection()
        .session_action_token
        .unwrap();
    for action in [
        crate::session_application::session_actions::SessionAction::Archive,
        crate::session_application::session_actions::SessionAction::Delete,
    ] {
        let pred_err = f
            .application
            .session_action(
                "codex-managed-pred",
                crate::session_application::session_actions::SessionActionRequest {
                    action,
                    token: pred_token.clone(),
                },
            )
            .await;
        assert!(matches!(
            pred_err,
            Err(SessionError::ConflictWithMessage(
                "A session action is already running"
            ))
        ));
    }
    let succ_token = writes
        .capture_organization(info.id.clone())
        .await
        .unwrap()
        .projection()
        .session_action_token
        .unwrap();
    let succ_delete_err = f
        .application
        .session_action(
            &info.id,
            crate::session_application::session_actions::SessionActionRequest {
                action: crate::session_application::session_actions::SessionAction::Delete,
                token: succ_token,
            },
        )
        .await;
    assert!(matches!(
        succ_delete_err,
        Err(SessionError::ConflictWithMessage(
            "A session action is already running"
        ))
    ));

    // Before startup finishes (simulating crash/hook failure before finish_worktree_transfer),
    // reopening the SQLite store preserves both fences, root claim, and the checkout on disk.
    {
        let ws_path_reopen = f
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .path
            .to_string_lossy()
            .into_owned();
        let reopened = crate::session_store::SessionStore::open(meta_root.clone(), ws_path_reopen)
            .await
            .unwrap();
        let crate::session_store::EffectiveOrganizationLookup::Known(pred_reopened) = reopened
            .effective_organization("codex-managed-pred".into(), CREATED.into(), false)
            .await
            .unwrap()
        else {
            panic!("expected predecessor organization view after reopen");
        };
        let crate::session_store::EffectiveOrganizationLookup::Known(succ_reopened) = reopened
            .effective_organization(info.id.clone(), info.created_at.clone(), false)
            .await
            .unwrap()
        else {
            panic!("expected successor organization view after reopen");
        };
        assert!(pred_reopened.transfer_blocked);
        assert!(succ_reopened.transfer_blocked);
        assert!(canonical_wt.is_dir());
        reopened.close().await.unwrap();
    }

    // Finishing the transfer removes only the successor fence while keeping predecessor fenced.
    writes.finish_worktree_transfer(&info.id).await.unwrap();
    assert!(
        !writes
            .organization(&info.id, &info.created_at, true)
            .await
            .unwrap()
            .transfer_blocked
    );
    assert!(
        writes
            .organization("codex-managed-pred", CREATED, false)
            .await
            .unwrap()
            .transfer_blocked
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_bound_worktree_transfer_leaves_org_absent_and_releases_root_on_delete() {
    let f = Fixture::new("sql-wt-bound-host", "codex", None).await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("bound-wt");
    let (canonical_wt, canonical_common) =
        init_git_repo_with_worktree(f._dir.path(), &wt_dir, "sql-bound");
    let root_str = canonical_wt.to_string_lossy().into_owned();
    let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
        &f,
        "codex-bound-pred",
        &canonical_wt,
        &canonical_common,
        "sql-bound",
        false,
    )
    .await;

    let (cmd, _) = handover_command("codex-bound-pred", "Continue bound worktree task.");
    let transfer = Request {
        root: root_str.clone(),
        branch: "sql-bound".into(),
        workspace: ws_path,
        closed_token,
        background_jobs_stopped: true,
    };

    let info = admit_for_test(f.state.clone(), cmd, transfer)
        .await
        .expect("ActivatedSql bound worktree transfer should admit cleanly");

    // Bound transfer leaves successor organization ProvenAbsent and fences both sessions.
    let writes = f.application.sql_writes().unwrap();
    let succ_view = writes
        .organization(&info.id, &info.created_at, true)
        .await
        .unwrap();
    assert!(succ_view.proven_absent);
    assert!(succ_view.transfer_blocked);
    assert!(succ_view.managed_worktree_custody.is_none());

    // Finish startup fence, close successor, and delete it -> root claim must be released!
    writes.finish_worktree_transfer(&info.id).await.unwrap();
    let delete_token = settle_session_closed_for_action(&f, &info.id).await;
    f.application
        .session_action(
            &info.id,
            crate::session_application::session_actions::SessionActionRequest {
                action: crate::session_application::session_actions::SessionAction::Delete,
                token: delete_token,
            },
        )
        .await
        .unwrap();

    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        assert!(
            org.permits_root(&root_str, "other-session"),
            "deleting a bound-worktree successor must release root-<sha256>.owner"
        );
    }
    assert!(
        writes
            .organization("codex-bound-pred", CREATED, false)
            .await
            .unwrap()
            .transfer_blocked
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_managed_worktree_removal_and_archive_release_root_claim() {
    let Some(_home) =
        private_home("activated_sql_managed_worktree_removal_and_archive_release_root_claim").await
    else {
        return;
    };
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();

    // 1. Explicit remove_managed_worktree releases root claim.
    {
        let f = Fixture::new("sql-wt-rem-host", "codex", None).await;
        let wt_record = provision_managed_worktree_for_repo(f._dir.path()).await;
        let canonical_wt = PathBuf::from(&wt_record.root);
        let canonical_common = PathBuf::from(&wt_record.common_dir);
        let root_str = wt_record.root.clone();
        let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
            &f,
            "codex-rem-pred",
            &canonical_wt,
            &canonical_common,
            &wt_record.branch,
            true,
        )
        .await;
        let (cmd, _) = handover_command("codex-rem-pred", "Continue managed worktree removal.");
        let info = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: wt_record.branch.clone(),
                workspace: ws_path,
                closed_token,
                background_jobs_stopped: true,
            },
        )
        .await
        .unwrap();
        let writes = f.application.sql_writes().unwrap();
        writes.finish_worktree_transfer(&info.id).await.unwrap();
        let token = settle_session_closed_for_action(&f, &info.id).await;
        let projection = f
            .application
            .remove_managed_worktree(&info.id, &token)
            .await
            .unwrap();
        assert_eq!(
            projection
                .managed_worktree
                .as_ref()
                .map(|w| w.cleanup_status),
            Some(ManagedWorktreeCleanupStatus::Removed)
        );
        {
            let workspace = f.state.workspace.lock().unwrap();
            let org = &workspace.as_ref().unwrap().metadata.organization;
            assert!(
                org.permits_root(&root_str, "other-session"),
                "remove_managed_worktree_sql must release root-<sha256>.owner"
            );
        }
        assert!(
            writes
                .organization("codex-rem-pred", CREATED, false)
                .await
                .unwrap()
                .transfer_blocked
        );
    }

    // 2. Archiving a closed transferred successor with a clean managed worktree releases root claim.
    {
        let f = Fixture::new("sql-wt-arch-host", "codex", None).await;
        let wt_record = provision_managed_worktree_for_repo(f._dir.path()).await;
        let canonical_wt = PathBuf::from(&wt_record.root);
        let canonical_common = PathBuf::from(&wt_record.common_dir);
        let root_str = wt_record.root.clone();
        let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
            &f,
            "codex-arch-pred",
            &canonical_wt,
            &canonical_common,
            &wt_record.branch,
            true,
        )
        .await;
        let (cmd, _) = handover_command("codex-arch-pred", "Continue managed worktree archive.");
        let info = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: wt_record.branch.clone(),
                workspace: ws_path,
                closed_token,
                background_jobs_stopped: true,
            },
        )
        .await
        .unwrap();
        let writes = f.application.sql_writes().unwrap();
        writes.finish_worktree_transfer(&info.id).await.unwrap();
        let token = settle_session_closed_for_action(&f, &info.id).await;
        f.application
            .session_action(
                &info.id,
                crate::session_application::session_actions::SessionActionRequest {
                    action: crate::session_application::session_actions::SessionAction::Archive,
                    token,
                },
            )
            .await
            .unwrap();
        let after = writes
            .organization(&info.id, &info.created_at, false)
            .await
            .unwrap();
        assert_eq!(after.effective_state, SessionState::Archived);
        assert_eq!(
            after
                .managed_worktree_custody
                .as_ref()
                .map(|w| w.cleanup_status),
            Some(ManagedWorktreeCleanupStatus::Removed)
        );
        {
            let workspace = f.state.workspace.lock().unwrap();
            let org = &workspace.as_ref().unwrap().metadata.organization;
            assert!(
                org.permits_root(&root_str, "other-session"),
                "archiving a session whose clean managed worktree was removed must release root-<sha256>.owner"
            );
        }
        assert!(
            writes
                .organization("codex-arch-pred", CREATED, false)
                .await
                .unwrap()
                .transfer_blocked
        );
    }

    // 3. Archiving a dirty transferred managed worktree retains root-<sha256>.owner for the successor.
    {
        let f = Fixture::new("sql-wt-dirty-host", "codex", None).await;
        let wt_record = provision_managed_worktree_for_repo(f._dir.path()).await;
        let canonical_wt = PathBuf::from(&wt_record.root);
        let canonical_common = PathBuf::from(&wt_record.common_dir);
        let root_str = wt_record.root.clone();
        let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
            &f,
            "codex-dirty-pred",
            &canonical_wt,
            &canonical_common,
            &wt_record.branch,
            true,
        )
        .await;
        let (cmd, _) = handover_command("codex-dirty-pred", "Keep dirty managed worktree claim.");
        let info = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: wt_record.branch.clone(),
                workspace: ws_path,
                closed_token,
                background_jobs_stopped: true,
            },
        )
        .await
        .unwrap();
        let writes = f.application.sql_writes().unwrap();
        writes.finish_worktree_transfer(&info.id).await.unwrap();
        std::fs::write(canonical_wt.join("dirty.txt"), "uncommitted\n").unwrap();
        let token = settle_session_closed_for_action(&f, &info.id).await;
        f.application
            .session_action(
                &info.id,
                crate::session_application::session_actions::SessionActionRequest {
                    action: crate::session_application::session_actions::SessionAction::Archive,
                    token,
                },
            )
            .await
            .unwrap();
        let after = writes
            .organization(&info.id, &info.created_at, false)
            .await
            .unwrap();
        assert_eq!(after.effective_state, SessionState::Archived);
        assert_eq!(
            after
                .managed_worktree_custody
                .as_ref()
                .map(|w| w.cleanup_status),
            Some(ManagedWorktreeCleanupStatus::RetainedDirty)
        );
        {
            let workspace = f.state.workspace.lock().unwrap();
            let org = &workspace.as_ref().unwrap().metadata.organization;
            assert!(org.permits_root(&root_str, &info.id));
            assert!(
                !org.permits_root(&root_str, "other-session"),
                "retaining a dirty managed worktree must keep root-<sha256>.owner held by successor"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_transfer_rejects_competing_sibling_sqlite_and_releases_root_claim() {
    let f = Fixture::new("sql-wt-sib-host", "codex", None).await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("sib-wt");
    let (canonical_wt, canonical_common) =
        init_git_repo_with_worktree(f._dir.path(), &wt_dir, "sql-sib");
    let root_str = canonical_wt.to_string_lossy().into_owned();
    let (ws_path, closed_token, wt_record) = seed_closed_codex_predecessor(
        &f,
        "codex-sib-pred",
        &canonical_wt,
        &canonical_common,
        "sql-sib",
        true,
    )
    .await;

    // Create a sibling SQLite workspace directory under the same claim_dir (without origin.json)
    // holding an active managed_worktree at the same canonical root.
    let meta_root = f
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .metadata
        .root_path();
    let claim_dir = claim_dir_for_meta_root(&meta_root);
    let sibling_repo_path = wt_parent.path().join("sibling-ws");
    std::fs::create_dir(&sibling_repo_path).unwrap();
    let sibling_ws_str = sibling_repo_path.to_string_lossy().into_owned();
    let sibling_meta_dir = claim_dir.join(workspace_hash(&sibling_repo_path));
    std::fs::create_dir_all(&sibling_meta_dir).unwrap();
    let sibling_store = crate::session_store::SessionStore::initialize(
        sibling_meta_dir.clone(),
        sibling_ws_str.clone(),
    )
    .await
    .unwrap();
    let mut sib_meta = crate::test_support::test_session_metadata(
        "sib-competitor",
        "Sibling",
        sibling_ws_str.clone(),
        "ended",
        CREATED,
        "2026-01-02T00:00:00Z",
    );
    sib_meta.lifecycle = "dead".into();
    sib_meta.lifecycle_phase = "ended".into();
    sibling_store
        .create_with_worktree(serde_json::to_value(&sib_meta).unwrap(), wt_record.unwrap())
        .await
        .unwrap();
    sibling_store.close().await.unwrap();
    crate::session_store::activate_store_fixture(&sibling_meta_dir, &sibling_ws_str);
    assert!(!sibling_meta_dir.join("origin.json").exists());

    let (cmd, _) = handover_command("codex-sib-pred", "Blocked by sibling SQLite workspace.");
    let res = admit_for_test(
        f.state.clone(),
        cmd,
        Request {
            root: root_str.clone(),
            branch: "sql-sib".into(),
            workspace: ws_path.clone(),
            closed_token: closed_token.clone(),
            background_jobs_stopped: true,
        },
    )
    .await;
    assert!(matches!(res, Err(SessionError::Conflict)));

    // Tentative root claim was released and predecessor remains unfenced in workspace A.
    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        assert!(org.permits_root(&root_str, "other-session"));
    }
    let writes = f.application.sql_writes().unwrap();
    assert!(
        !writes
            .organization("codex-sib-pred", CREATED, false)
            .await
            .unwrap()
            .transfer_blocked
    );

    // Once sibling SQLite marks its managed worktree Removed, transfer in workspace A succeeds.
    let sibling_store = crate::session_store::SessionStore::open(sibling_meta_dir, sibling_ws_str)
        .await
        .unwrap();
    sibling_store
        .apply_organization_mutation(crate::session_store::OrganizationMutation {
            id: "sib-competitor".into(),
            created_at: CREATED.into(),
            expected_revision: 1,
            now: "2026-01-03T00:00:00Z".into(),
            intent:
                crate::session_store::OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                    cleanup_status: ManagedWorktreeCleanupStatus::Removed,
                    cleanup_note: None,
                },
        })
        .await
        .unwrap();
    sibling_store.close().await.unwrap();

    let (cmd2, _) = handover_command("codex-sib-pred", "Now unblocked after sibling removal.");
    let admitted = admit_for_test(
        f.state.clone(),
        cmd2,
        Request {
            root: root_str,
            branch: "sql-sib".into(),
            workspace: ws_path,
            closed_token,
            background_jobs_stopped: true,
        },
    )
    .await
    .unwrap();
    assert!(
        writes
            .organization(&admitted.id, &admitted.created_at, true)
            .await
            .unwrap()
            .transfer_blocked
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_transfer_rejects_reserved_or_live_predecessor_without_stranding_root_claim()
{
    let f = Fixture::new("sql-wt-race-host", "codex", None).await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("race-wt");
    let (canonical_wt, canonical_common) =
        init_git_repo_with_worktree(f._dir.path(), &wt_dir, "sql-race");
    let root_str = canonical_wt.to_string_lossy().into_owned();
    let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
        &f,
        "codex-race-pred",
        &canonical_wt,
        &canonical_common,
        "sql-race",
        true,
    )
    .await;

    // 1. Live predecessor handle in state.sessions must reject transfer.
    {
        let mut live_info = crate::test_support::test_session_info(
            "codex-race-pred",
            "Live predecessor",
            root_str.clone(),
            "running",
            CREATED,
        );
        live_info.lifecycle = "alive".into();
        live_info.lifecycle_phase = "active".into();
        let (live_handle, _rx) = crate::session_application::sql_fixture::live_handle(live_info);
        f.state
            .sessions
            .lock()
            .unwrap()
            .insert("codex-race-pred".into(), live_handle);

        let (cmd, _) = handover_command("codex-race-pred", "Blocked by live predecessor.");
        let res = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: "sql-race".into(),
                workspace: ws_path.clone(),
                closed_token: closed_token.clone(),
                background_jobs_stopped: true,
            },
        )
        .await;
        assert!(matches!(
            res,
            Err(SessionError::Conflict | SessionError::ConflictWithMessage(_))
        ));
        f.state.sessions.lock().unwrap().remove("codex-race-pred");
    }

    // 2. Live peer session using the same worktree must reject transfer.
    {
        let mut peer_info = crate::test_support::test_session_info(
            "live-peer-session",
            "Live peer",
            root_str.clone(),
            "running",
            CREATED,
        );
        peer_info.lifecycle = "alive".into();
        peer_info.lifecycle_phase = "active".into();
        let (peer_handle, _rx) = crate::session_application::sql_fixture::live_handle(peer_info);
        f.state
            .sessions
            .lock()
            .unwrap()
            .insert("live-peer-session".into(), peer_handle);

        let (cmd, _) = handover_command("codex-race-pred", "Blocked by live peer.");
        let res = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: "sql-race".into(),
                workspace: ws_path.clone(),
                closed_token: closed_token.clone(),
                background_jobs_stopped: true,
            },
        )
        .await;
        assert!(matches!(
            res,
            Err(SessionError::Conflict | SessionError::ConflictWithMessage(_))
        ));
        f.state.sessions.lock().unwrap().remove("live-peer-session");
    }

    // 3. Hold org.reserve("codex-race-pred") as a concurrent resume or organization action does.
    let guard = {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        org.reserve("codex-race-pred").unwrap()
    };
    let (cmd, _) = handover_command("codex-race-pred", "Blocked by concurrent action.");
    let res = admit_for_test(
        f.state.clone(),
        cmd,
        Request {
            root: root_str.clone(),
            branch: "sql-race".into(),
            workspace: ws_path.clone(),
            closed_token: closed_token.clone(),
            background_jobs_stopped: true,
        },
    )
    .await;
    assert!(matches!(res, Err(SessionError::Conflict)));
    drop(guard);

    // No root claim or fence was left behind by any of the rejected attempts.
    {
        let workspace = f.state.workspace.lock().unwrap();
        let org = &workspace.as_ref().unwrap().metadata.organization;
        assert!(org.permits_root(&root_str, "other-session"));
    }
    let writes = f.application.sql_writes().unwrap();
    assert!(
        !writes
            .organization("codex-race-pred", CREATED, false)
            .await
            .unwrap()
            .transfer_blocked
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activated_sql_transfer_post_claim_failure_and_cancellation_release_root_claim() {
    let _serial = crate::runtime::peon_runtime::diagnostic_test_guard();
    let f = Fixture::new("sql-wt-postclaim-host", "codex", None).await;
    let wt_parent = tempfile::tempdir().unwrap();
    let wt_dir = wt_parent.path().join("postclaim-wt");
    let (canonical_wt, canonical_common) =
        init_git_repo_with_worktree(f._dir.path(), &wt_dir, "sql-postclaim");
    let root_str = canonical_wt.to_string_lossy().into_owned();
    let (ws_path, closed_token, _) = seed_closed_codex_predecessor(
        &f,
        "codex-postclaim-pred",
        &canonical_wt,
        &canonical_common,
        "sql-postclaim",
        true,
    )
    .await;

    // A. Failure inside ExecutionRequest AFTER acquire_transfer_root_and_leases wrote root claim.
    let claimed_id = Arc::new(std::sync::Mutex::new(None::<String>));
    {
        let hook_state = f.state.clone();
        let hook_root = root_str.clone();
        let hook_claimed_id = claimed_id.clone();
        install_post_claim_hook(root_str.clone(), move |to_id, root| async move {
            assert_eq!(root, hook_root);
            {
                let workspace = hook_state.workspace.lock().unwrap();
                let org = &workspace.as_ref().unwrap().metadata.organization;
                assert!(org.permits_root(&root, &to_id));
                assert!(!org.permits_root(&root, "other-session"));
            }
            *hook_claimed_id.lock().unwrap() = Some(to_id);
            // Flip predecessor to live right before ExecutionRequest runs.
            let mut live_info = crate::test_support::test_session_info(
                "codex-postclaim-pred",
                "Raced live predecessor",
                root,
                "running",
                CREATED,
            );
            live_info.lifecycle = "alive".into();
            live_info.lifecycle_phase = "active".into();
            let (live_handle, _rx) =
                crate::session_application::sql_fixture::live_handle(live_info);
            hook_state
                .sessions
                .lock()
                .unwrap()
                .insert("codex-postclaim-pred".into(), live_handle);
        });

        let (cmd, _) = handover_command("codex-postclaim-pred", "Fails after root claim.");
        let res = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: "sql-postclaim".into(),
                workspace: ws_path.clone(),
                closed_token: closed_token.clone(),
                background_jobs_stopped: true,
            },
        )
        .await;
        assert!(matches!(res, Err(SessionError::Conflict)));
        f.state
            .sessions
            .lock()
            .unwrap()
            .remove("codex-postclaim-pred");
        let to_id = claimed_id
            .lock()
            .unwrap()
            .take()
            .expect("post-claim hook must have run after acquire_transfer_root_and_leases");
        assert!(!f.state.sessions.lock().unwrap().contains_key(&to_id));
        assert!(f.store.get(to_id).await.unwrap().is_none());
        {
            let workspace = f.state.workspace.lock().unwrap();
            let org = &workspace.as_ref().unwrap().metadata.organization;
            assert!(
                org.permits_root(&root_str, "other-session"),
                "post-claim ExecutionRequest failure must release root-<sha256>.owner"
            );
        }
    }

    // B. Dropping/cancelling the outer HTTP future AFTER acquire_transfer_root_and_leases
    //    must still allow the spawned critical section to release root-<sha256>.owner on failure.
    {
        let (claimed_tx, claimed_rx) = tokio::sync::oneshot::channel::<String>();
        let (proceed_tx, proceed_rx) = tokio::sync::oneshot::channel::<()>();
        let hook_state = f.state.clone();
        let hook_root = root_str.clone();
        install_post_claim_hook(root_str.clone(), move |to_id, root| async move {
            assert_eq!(root, hook_root);
            {
                let workspace = hook_state.workspace.lock().unwrap();
                let org = &workspace.as_ref().unwrap().metadata.organization;
                assert!(org.permits_root(&root, &to_id));
                assert!(!org.permits_root(&root, "other-session"));
            }
            let _ = claimed_tx.send(to_id);
            let _ = proceed_rx.await;
        });

        let (cmd, _) = handover_command("codex-postclaim-pred", "Cancelled after root claim.");
        let mut admit_fut = Box::pin(admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: "sql-postclaim".into(),
                workspace: ws_path.clone(),
                closed_token: closed_token.clone(),
                background_jobs_stopped: true,
            },
        ));
        let cancelled_to_id = tokio::select! {
            res = &mut admit_fut => panic!("expected post-claim hook to pause admission, got {res:?}"),
            id = claimed_rx => id.unwrap(),
        };
        // Simulate HTTP client disconnect by dropping the outer future while root claim is held.
        // Without touching the predecessor, CallerAliveGuard alone must abort before
        // `exec_req.grant()` so we neither commit an orphaned `creating` session nor strand
        // `root-<sha256>.owner`.
        drop(admit_fut);
        let _ = proceed_tx.send(());

        // Wait up to 3s for the detached spawned task to abort & release root claim.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let released = {
                let workspace = f.state.workspace.lock().unwrap();
                workspace
                    .as_ref()
                    .unwrap()
                    .metadata
                    .organization
                    .permits_root(&root_str, "other-session")
            };
            if released {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "cancelled transfer left root-<sha256>.owner stranded"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!f
            .state
            .sessions
            .lock()
            .unwrap()
            .contains_key(&cancelled_to_id));
        assert!(f.store.get(cancelled_to_id).await.unwrap().is_none());
        let writes = f.application.sql_writes().unwrap();
        assert!(
            !writes
                .organization("codex-postclaim-pred", CREATED, false)
                .await
                .unwrap()
                .transfer_blocked,
            "cancelled transfer must not fence predecessor"
        );
    }

    // C. Active peer session committed in SQLite with a matching `worktreeBinding.root`
    //    (even before mirroring into `state.sessions`) must cause SQLite transfer admission
    //    to reject with Conflict and release `root-<sha256>.owner`.
    {
        let peer_store = f.store.clone();
        let peer_ws = ws_path.clone();
        let peer_root = root_str.clone();
        let peer_common = canonical_common.to_string_lossy().into_owned();
        install_post_claim_hook(root_str.clone(), move |_to_id, _root| async move {
            let mut peer_meta = crate::test_support::test_session_metadata(
                "active-sql-peer",
                "Active SQL peer",
                peer_ws,
                "running",
                CREATED,
                "2026-01-02T00:00:00Z",
            );
            peer_meta.lifecycle = "alive".into();
            peer_meta.lifecycle_phase = "active".into();
            peer_meta.worktree_binding = Some(WorktreeBinding {
                root: peer_root,
                common_dir: peer_common,
            });
            peer_store
                .create(serde_json::to_value(&peer_meta).unwrap())
                .await
                .unwrap();
        });

        let (cmd, _) = handover_command("codex-postclaim-pred", "Blocked by active SQL peer.");
        let res = admit_for_test(
            f.state.clone(),
            cmd,
            Request {
                root: root_str.clone(),
                branch: "sql-postclaim".into(),
                workspace: ws_path,
                closed_token,
                background_jobs_stopped: true,
            },
        )
        .await;
        assert!(matches!(res, Err(SessionError::Conflict)));
        {
            let workspace = f.state.workspace.lock().unwrap();
            let org = &workspace.as_ref().unwrap().metadata.organization;
            assert!(
                org.permits_root(&root_str, "other-session"),
                "SQLite competing-active-binding rejection must release root-<sha256>.owner"
            );
        }
    }
}
