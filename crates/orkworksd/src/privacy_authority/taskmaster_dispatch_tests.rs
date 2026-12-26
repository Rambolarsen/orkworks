//! Real-process qualification tests for live Taskmaster Brain analysis CLI
//! privacy disclosure, reviewed-disclosure approval, process-start admission,
//! post-send result-publication revalidation, symlinked shim preservation, and
//! non-failure privacy-blocked status (#2174).
#![cfg(unix)]

use super::{
    taskmaster_dispatch::{prepare_brain_admission, TaskmasterPrivacyBlockReason},
    taskmaster_route::{
        approve_taskmaster_review, prepare_taskmaster_review, TaskmasterReviewToken,
    },
    Purpose, Store,
};
use crate::{
    taskmaster::{
        brain_analysis::{
            BackgroundTriggerOutcome, BrainAnalysisAdmission, BrainAnalysisStatusResponse,
            TestNativeSpawnObserver, TestSpawnPause,
        },
        brain_analysis_store::{
            BackgroundUsageStore, BrainAnalysisRunState, BrainAnalysisStore,
            DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY,
        },
        knowledge::test_support::{activation, bundle_value, TEST_PUBLIC_KEY},
        readiness_rubric::CONCEPT_IDS,
        runtime::{TaskmasterRuntime, TaskmasterSelection, TaskmasterSettings},
    },
    workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
    AppState,
};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn make_signed_bundle(version: &str, sequence: u64) -> serde_json::Value {
    let mut bundle = bundle_value("valid-activation.json");
    bundle["formatVersion"] = serde_json::json!(2);
    bundle["version"] = serde_json::json!(version);
    bundle["sequence"] = serde_json::json!(sequence);
    bundle["capabilities"] =
        serde_json::json!(["taskmaster-assessment-v1", "taskmaster-readiness-v1"]);
    let pages = bundle["pages"].as_array().cloned().unwrap_or_default();
    let first_id = pages[0]["id"].as_str().unwrap().to_string();
    let first_sha = pages[0]["sha256"].as_str().unwrap().to_string();
    bundle["readinessRubric"] = serde_json::json!({
        "id": "brain-agent-readiness",
        "revision": sequence,
        "concepts": CONCEPT_IDS.iter().map(|id| {
            serde_json::json!({
                "conceptId": id,
                "pageId": first_id,
                "pageSha256": first_sha,
                "levels": ["Implicit", "Discoverable", "Usable", "Integrated", "Adaptive"]
            })
        }).collect::<Vec<_>>()
    });
    bundle
}

fn valid_analysis_json(rec_title: &str) -> String {
    serde_json::json!({
        "summary": "Verified repository readiness via privacy-admitted CLI run.",
        "concepts": CONCEPT_IDS.iter().map(|id| {
            serde_json::json!({
                "conceptId": id,
                "maturity": 3,
                "rationale": format!("Inspected {id}."),
                "nextStep": format!("Improve {id}."),
                "evidencePaths": ["AGENTS.md"]
            })
        }).collect::<Vec<_>>(),
        "recommendations": [{
            "title": rec_title,
            "summary": "Add deterministic verification.",
            "proposedImprovement": "Add scripts/verify.sh.",
            "expectedBenefit": "Catches regressions early.",
            "targetSurface": "tooling",
            "priority": "high",
            "conceptIds": ["verification"],
            "evidencePaths": ["AGENTS.md"],
            "verificationHint": "Run scripts/verify.sh."
        }]
    })
    .to_string()
}

fn codex_jsonl_output(rec_title: &str) -> String {
    let line = serde_json::json!({
        "type": "item.completed",
        "item": {
            "type": "agent_message",
            "text": valid_analysis_json(rec_title)
        }
    })
    .to_string();
    format!("{line}\n")
}

fn claude_json_output(rec_title: &str) -> String {
    let structured: serde_json::Value =
        serde_json::from_str(&valid_analysis_json(rec_title)).unwrap();
    serde_json::json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "structured_output": structured
    })
    .to_string()
}

fn init_git_repo(dir: &Path) -> String {
    let repo = git2::Repository::init(dir).unwrap();
    fs::write(dir.join("AGENTS.md"), "# Agent Guide\n").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("AGENTS.md")).unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "initial", &tree, &[])
        .unwrap()
        .to_string()
}

fn commit_file(dir: &Path, name: &str, content: &str, message: &str) -> String {
    let repo = git2::Repository::open(dir).unwrap();
    fs::write(dir.join(name), content).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new(name)).unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let parent = repo.head().unwrap().peel_to_commit().unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &[&parent])
        .unwrap()
        .to_string()
}

struct BrainPrivacyFixture {
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    metadata_root: PathBuf,
    runtime_root: PathBuf,
    bin_dir: PathBuf,
    state: Arc<AppState>,
    store: Arc<Store>,
}

impl BrainPrivacyFixture {
    fn new(
        provider: &str,
        model: &str,
        reasoning_effort: Option<&str>,
        background_enabled: bool,
    ) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let workspace_raw = temp.path().join("workspace");
        let bin_dir = temp.path().join("bin");
        fs::create_dir_all(&workspace_raw).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        init_git_repo(&workspace_raw);

        let mut state = crate::test_support::test_app_state_with_workspace(&workspace_raw);
        let identity = Arc::new(WorkspaceIdentity::resolve(&workspace_raw).unwrap());
        let canonical = identity.canonical_path().to_path_buf();
        let metadata_root = {
            let mut guard = state.workspace.lock().unwrap();
            let current = guard.as_mut().unwrap();
            current.path = canonical.clone();
            current.adopted_identity = Some(identity.clone());
            let root = current.metadata.root_path();
            crate::workspace_runtime::write_origin_file_if_absent(&root, &canonical);
            root
        };
        let user_data = temp.path().join("user-data");
        fs::create_dir_all(&user_data).unwrap();
        let store = Arc::new(Store::new(user_data));
        Arc::get_mut(&mut state)
            .unwrap()
            .providers
            .set_privacy_authority_for_tests(store.clone());
        state
            .brain_analysis
            .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.into()));

        let runtime_root = metadata_root.join("taskmaster");
        let runtime = TaskmasterRuntime::open_fixture(runtime_root.clone());
        let bundle = make_signed_bundle("brain-5", 1);
        runtime
            .activate_knowledge(&activation(bundle, false))
            .unwrap();
        let mut settings = TaskmasterSettings::default();
        settings.enabled = true;
        settings.background_brain_analysis = background_enabled;
        settings.selection = Some(TaskmasterSelection {
            provider: provider.into(),
            model: model.into(),
            reasoning_effort: reasoning_effort.map(str::to_owned),
            ollama_base_url: None,
        });
        runtime.replace_settings(settings).unwrap();

        Self {
            _temp: temp,
            workspace: canonical,
            metadata_root,
            runtime_root,
            bin_dir,
            state,
            store,
        }
    }

    fn approve(&self, purpose: Purpose) {
        let review = prepare_taskmaster_review(&self.state, purpose)
            .unwrap_or_else(|err| panic!("prepare review for {purpose:?} failed: {err:?}"));
        let expected_revision = serde_json::from_value(review["expectedRevision"].clone()).unwrap();
        let token: TaskmasterReviewToken =
            serde_json::from_value(review["reviewToken"].clone()).unwrap();
        approve_taskmaster_review(&self.state, purpose, expected_revision, token)
            .unwrap_or_else(|err| panic!("approve review for {purpose:?} failed: {err:?}"));
    }

    fn status(&self) -> BrainAnalysisStatusResponse {
        self.state
            .brain_analysis
            .status(&self.state, &self.runtime_root)
    }

    fn trigger_manual(&self) -> BrainAnalysisAdmission {
        self.state
            .brain_analysis
            .trigger_manual(self.state.clone(), self.runtime_root.clone())
    }

    fn trigger_background(&self) -> BackgroundTriggerOutcome {
        self.state
            .brain_analysis
            .maybe_trigger_background(self.state.clone(), self.runtime_root.clone())
    }

    async fn wait_for_run_terminal(&self, timeout: Duration) -> BrainAnalysisRunState {
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.status();
            if let Some(run) = status.run {
                if run.state != BrainAnalysisRunState::Running {
                    return run.state;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for Brain analysis run to reach terminal state"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

#[tokio::test]
async fn brain_analysis_manual_and_background_block_without_grant_with_zero_spawns() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), true);
    let spawn_marker = fixture.bin_dir.join("spawned");
    let payload_path = fixture.bin_dir.join("payload.jsonl");
    fs::write(&payload_path, codex_jsonl_output("Add verify script")).unwrap();
    let script = fixture.bin_dir.join("codex-stub");
    crate::test_support::write_test_executable(
        &script,
        &format!(
            "#!/bin/sh\ntouch '{}'\ncat '{}'\n",
            spawn_marker.display(),
            payload_path.display()
        ),
    );
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", script);

    // 1. Before approval: status reports configured + typed privacy blocks (not unconfigured/error).
    let initial = fixture.status();
    assert!(initial.configured);
    assert_eq!(initial.unavailable_reason, None);
    assert_eq!(
        initial.privacy_blocked_reason.as_deref(),
        Some("privacy_awaiting_acknowledgement")
    );
    assert_eq!(
        initial.background_privacy_blocked_reason.as_deref(),
        Some("privacy_awaiting_acknowledgement")
    );

    // Manual trigger blocks cleanly with zero spawns.
    let manual_denied = fixture.trigger_manual();
    assert_eq!(manual_denied.outcome, "blocked");
    assert_eq!(
        manual_denied.blocked_reason.as_deref(),
        Some("privacy_awaiting_acknowledgement")
    );
    assert!(manual_denied.run_id.is_none());
    assert!(
        !spawn_marker.exists(),
        "denied manual trigger must not spawn CLI"
    );

    // Background trigger blocks cleanly with zero spawns and zero daily budget consumed.
    assert_eq!(
        fixture.trigger_background(),
        BackgroundTriggerOutcome::Blocked
    );
    assert!(
        !spawn_marker.exists(),
        "denied background trigger must not spawn CLI"
    );
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    assert!(BackgroundUsageStore::open(&fixture.runtime_root)
        .can_run_background(&today, DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY)
        .unwrap());

    // 2. Approve ONLY TaskmasterManual: manual succeeds while background remains blocked.
    fixture.approve(Purpose::TaskmasterManual);
    let after_manual_grant = fixture.status();
    assert_eq!(after_manual_grant.privacy_blocked_reason, None);
    assert_eq!(
        after_manual_grant
            .background_privacy_blocked_reason
            .as_deref(),
        Some("privacy_awaiting_acknowledgement")
    );
    assert_eq!(
        fixture.trigger_background(),
        BackgroundTriggerOutcome::Blocked,
        "manual grant must never authorize background Brain analysis"
    );
    assert!(!spawn_marker.exists());

    let manual_started = fixture.trigger_manual();
    assert_eq!(manual_started.outcome, "started");
    assert_eq!(
        fixture.wait_for_run_terminal(Duration::from_secs(10)).await,
        BrainAnalysisRunState::Succeeded
    );
    assert!(
        spawn_marker.exists(),
        "approved manual trigger must spawn CLI"
    );
    let after_manual_run = BrainAnalysisStore::open(&fixture.metadata_root)
        .load()
        .unwrap();
    assert_eq!(after_manual_run.snapshots.len(), 1);

    // 3. Approve TaskmasterBackground independently, advance HEAD & clear cooldown -> background succeeds.
    fixture.approve(Purpose::TaskmasterBackground);
    assert_eq!(fixture.status().background_privacy_blocked_reason, None);
    commit_file(
        &fixture.workspace,
        "README.md",
        "# Updated\n",
        "advance head",
    );
    let mut aged = after_manual_run;
    let old_ts = "2020-01-01T00:00:00Z".to_string();
    if let Some(run) = aged.current_run.as_mut() {
        run.started_at = old_ts.clone();
        run.completed_at = Some(old_ts.clone());
    }
    for snap in &mut aged.snapshots {
        snap.started_at = old_ts.clone();
        snap.completed_at = old_ts.clone();
    }
    fs::write(
        fixture.metadata_root.join("brain-analysis.json"),
        serde_json::to_vec_pretty(&aged).unwrap(),
    )
    .unwrap();

    assert!(matches!(
        fixture.trigger_background(),
        BackgroundTriggerOutcome::Started { .. }
    ));
    assert_eq!(
        fixture.wait_for_run_terminal(Duration::from_secs(10)).await,
        BrainAnalysisRunState::Succeeded
    );
    let after_bg_run = BrainAnalysisStore::open(&fixture.metadata_root)
        .load()
        .unwrap();
    assert_eq!(after_bg_run.snapshots.len(), 2);
}

#[tokio::test]
async fn brain_analysis_revocation_in_flight_discards_output_and_records_blocked_not_failed() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let started_marker = fixture.bin_dir.join("started");
    let release_marker = fixture.bin_dir.join("release");
    let payload_path = fixture.bin_dir.join("payload.jsonl");
    fs::write(&payload_path, codex_jsonl_output("Must be discarded")).unwrap();

    let script = fixture.bin_dir.join("codex-inflight");
    crate::test_support::write_test_executable(
        &script,
        &format!(
            "#!/bin/sh\ntouch '{}'\nwhile [ ! -f '{}' ]; do sleep 0.05; done\ncat '{}'\n",
            started_marker.display(),
            release_marker.display(),
            payload_path.display()
        ),
    );
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", script);
    fixture.approve(Purpose::TaskmasterManual);

    let admission = fixture.trigger_manual();
    assert_eq!(admission.outcome, "started");

    // Wait until the real CLI subprocess is running.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !started_marker.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(started_marker.exists(), "stub CLI should have started");

    // Revoke all stored grants while the CLI is mid-flight, then allow CLI to exit cleanly.
    let rev = fixture.store.inspect().unwrap().revision;
    fixture.store.revoke_all(rev).unwrap();
    fs::write(&release_marker, "go").unwrap();

    assert_eq!(
        fixture.wait_for_run_terminal(Duration::from_secs(10)).await,
        BrainAnalysisRunState::Blocked
    );

    let stored = BrainAnalysisStore::open(&fixture.metadata_root)
        .load()
        .unwrap();
    assert!(
        stored.snapshots.is_empty(),
        "revoked in-flight run must discard snapshot"
    );
    let run = stored.current_run.expect("blocked run record");
    assert_eq!(run.state, BrainAnalysisRunState::Blocked);
    assert_eq!(
        run.blocked_reason.as_deref(),
        Some("privacy_discarded_after_send")
    );
    assert_eq!(
        run.error, None,
        "discarded run must not be recorded as failed error"
    );
    assert!(run.snapshot_id.is_none());

    let recs = fixture
        .state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .recommendation_store
        .list()
        .unwrap();
    assert!(
        recs.is_empty(),
        "revoked in-flight run must not publish recommendations"
    );
}

#[tokio::test]
async fn brain_analysis_symlink_shim_preserves_argv0_and_retarget_invalidates_grant() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let payload_path = fixture.bin_dir.join("payload.jsonl");
    fs::write(&payload_path, codex_jsonl_output("Shim argv0 preserved")).unwrap();
    let v2_marker = fixture.bin_dir.join("v2-spawned");

    let target_v1 = fixture.bin_dir.join("mise-dispatcher-v1");
    crate::test_support::write_test_executable(
        &target_v1,
        &format!(
            "#!/bin/sh\nif [ \"$(basename \"$0\")\" != \"codex\" ]; then echo \"bad argv0: $0\" >&2; exit 42; fi\ncat '{}'\n",
            payload_path.display()
        ),
    );
    let target_v2 = fixture.bin_dir.join("mise-dispatcher-v2");
    crate::test_support::write_test_executable(
        &target_v2,
        &format!(
            "#!/bin/sh\ntouch '{}'\ncat '{}'\n",
            v2_marker.display(),
            payload_path.display()
        ),
    );
    let shim = fixture.bin_dir.join("codex");
    symlink(&target_v1, &shim).unwrap();
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", shim.clone());

    fixture.approve(Purpose::TaskmasterManual);
    let started = fixture.trigger_manual();
    assert_eq!(started.outcome, "started");
    assert_eq!(
        fixture.wait_for_run_terminal(Duration::from_secs(10)).await,
        BrainAnalysisRunState::Succeeded,
        "symlinked dispatcher must receive configured shim name in $0"
    );

    // Retarget symlink from v1 -> v2: existing grant must no longer match.
    fs::remove_file(&shim).unwrap();
    symlink(&target_v2, &shim).unwrap();

    let status = fixture.status();
    assert_eq!(
        status.privacy_blocked_reason.as_deref(),
        Some("privacy_changed_route_or_scope")
    );
    let denied = fixture.trigger_manual();
    assert_eq!(denied.outcome, "blocked");
    assert_eq!(
        denied.blocked_reason.as_deref(),
        Some("privacy_changed_route_or_scope")
    );
    assert!(
        !v2_marker.exists(),
        "retargeted symlink must never be spawned under stale grant"
    );
}

#[tokio::test]
async fn brain_analysis_distinguishes_recovery_corrupt_changed_effort_and_workspace_isolation() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let script = fixture.bin_dir.join("codex-stub");
    crate::test_support::write_test_executable(&script, "#!/bin/sh\nexit 0\n");
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", script.clone());
    fixture.approve(Purpose::TaskmasterManual);

    // 1. Changing reasoning effort without revoking produces privacy_changed_route_or_scope.
    let runtime = TaskmasterRuntime::open_fixture(fixture.runtime_root.clone());
    let mut settings = runtime.status(None).settings;
    settings.selection.as_mut().unwrap().reasoning_effort = Some("high".into());
    runtime.replace_settings(settings.clone()).unwrap();
    assert_eq!(
        fixture.status().privacy_blocked_reason.as_deref(),
        Some("privacy_changed_route_or_scope")
    );
    assert_eq!(
        fixture.trigger_manual().blocked_reason.as_deref(),
        Some("privacy_changed_route_or_scope")
    );

    // Restore effort so grant matches again.
    settings.selection.as_mut().unwrap().reasoning_effort = Some("medium".into());
    runtime.replace_settings(settings).unwrap();
    assert_eq!(fixture.status().privacy_blocked_reason, None);

    // 2. Workspace B must NOT inherit Workspace A's grant.
    let workspace_b_raw = fixture._temp.path().join("workspace-b");
    fs::create_dir_all(&workspace_b_raw).unwrap();
    init_git_repo(&workspace_b_raw);
    let mut state_b = crate::test_support::test_app_state_with_workspace(&workspace_b_raw);
    let identity_b = Arc::new(WorkspaceIdentity::resolve(&workspace_b_raw).unwrap());
    let canonical_b = identity_b.canonical_path().to_path_buf();
    {
        let mut guard = state_b.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical_b.clone();
        current.adopted_identity = Some(identity_b);
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical_b,
        );
    }
    Arc::get_mut(&mut state_b)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(fixture.store.clone());
    state_b
        .brain_analysis
        .set_test_knowledge_key(Some(TEST_PUBLIC_KEY.into()));
    state_b.brain_analysis.set_test_executable("codex", script);
    let status_b = state_b
        .brain_analysis
        .status(&state_b, &fixture.runtime_root);
    assert_eq!(
        status_b.privacy_blocked_reason.as_deref(),
        Some("privacy_awaiting_acknowledgement")
    );

    // 3. Pending publication marker reports privacy_recovery_unavailable.
    let pending_id = uuid::Uuid::new_v4();
    fixture.store.simulate_pending(pending_id).unwrap();
    assert_eq!(
        fixture.status().privacy_blocked_reason.as_deref(),
        Some("privacy_recovery_unavailable")
    );
    assert_eq!(
        fixture.trigger_manual().blocked_reason.as_deref(),
        Some("privacy_recovery_unavailable")
    );
    fixture.store.recover_empty(pending_id).unwrap();

    // 4. Corrupt authority document reports privacy_authority_unavailable.
    fs::write(fixture.store.document_path(), "{corrupt").unwrap();
    assert_eq!(
        fixture.status().privacy_blocked_reason.as_deref(),
        Some("privacy_authority_unavailable")
    );
    assert_eq!(
        fixture.trigger_manual().blocked_reason.as_deref(),
        Some("privacy_authority_unavailable")
    );
}

#[tokio::test]
async fn brain_analysis_claude_code_admitted_and_manual_independent_of_background_off() {
    let fixture = BrainPrivacyFixture::new("claude-code", "claude-sonnet-4-6", None, true);
    let payload_path = fixture.bin_dir.join("claude.json");
    fs::write(&payload_path, claude_json_output("Claude recommendation")).unwrap();
    let script = fixture.bin_dir.join("claude-stub");
    crate::test_support::write_test_executable(
        &script,
        &format!("#!/bin/sh\ncat '{}'\n", payload_path.display()),
    );
    fixture
        .state
        .brain_analysis
        .set_test_executable("claude-code", script);

    fixture.approve(Purpose::TaskmasterManual);
    fixture.approve(Purpose::TaskmasterBackground);
    assert_eq!(fixture.status().privacy_blocked_reason, None);
    assert_eq!(fixture.status().background_privacy_blocked_reason, None);

    // Disabling backgroundBrainAnalysis via settings revocation preserves TaskmasterManual.
    let runtime = TaskmasterRuntime::open_fixture(fixture.runtime_root.clone());
    let mut settings = runtime.status(None).settings;
    settings.background_brain_analysis = false;
    assert!(runtime
        .replace_settings_with_durable_reconcile(settings, |prev, next| {
            super::revoke_taskmaster_for_settings_change(&fixture.state, prev, next).map_err(|_| {
                crate::taskmaster::runtime::SettingsReplaceError::Unavailable("revoke".into())
            })
        })
        .is_ok());

    // Manual Claude run still succeeds cleanly after background is disabled.
    assert_eq!(fixture.status().privacy_blocked_reason, None);
    let started = fixture.trigger_manual();
    assert_eq!(started.outcome, "started");
    assert_eq!(
        fixture.wait_for_run_terminal(Duration::from_secs(10)).await,
        BrainAnalysisRunState::Succeeded
    );
    let stored = BrainAnalysisStore::open(&fixture.metadata_root)
        .load()
        .unwrap();
    assert_eq!(stored.snapshots.len(), 1);
    assert_eq!(stored.snapshots[0].provider, "claude-code");
}

#[tokio::test]
async fn brain_analysis_status_reports_missing_cli_as_unavailable_not_privacy_changed() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    // Point test executable to a nonexistent absolute path so resolution fails.
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", fixture.bin_dir.join("missing-codex-binary"));

    let status = fixture.status();
    assert!(status.configured);
    assert!(
        status.unavailable_reason.is_some(),
        "missing CLI executable must populate unavailable_reason"
    );
    assert_eq!(
        status.privacy_blocked_reason, None,
        "missing CLI executable must not falsely report privacy_changed_route_or_scope"
    );
    let admission = fixture.trigger_manual();
    assert_eq!(admission.outcome, "unavailable");
    assert_eq!(admission.blocked_reason, None);
}

#[test]
fn admit_process_spawn_fences_workspace_adoption_across_spawn() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let script = fixture.bin_dir.join("codex-stub");
    crate::test_support::write_test_executable(&script, "#!/bin/sh\nexit 0\n");
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", script);
    fixture.approve(Purpose::TaskmasterManual);

    let runtime = TaskmasterRuntime::open_fixture(fixture.runtime_root.clone());
    let receipt = prepare_brain_admission(&fixture.state, &runtime, Purpose::TaskmasterManual)
        .expect("approved receipt")
        .expect("privacy authority attached");

    // 1. Positive path: `projection_lock` must be held during `spawn()`.
    let fence_held_in_spawn = Arc::new(AtomicBool::new(false));
    let fence_probe = fence_held_in_spawn.clone();
    let state_probe = fixture.state.clone();
    let ok_result: Result<Result<(), ()>, TaskmasterPrivacyBlockReason> = receipt
        .admit_process_spawn(&fixture.state, &runtime, move || {
            fence_probe.store(
                state_probe.projection_lock.try_lock().is_err(),
                Ordering::SeqCst,
            );
            Ok(())
        });
    assert!(matches!(ok_result, Ok(Ok(()))));
    assert!(
        fence_held_in_spawn.load(Ordering::SeqCst),
        "projection_lock workspace-adoption fence must be held across process spawn"
    );

    // 2. Concurrent workspace replacement under `projection_lock` must block
    //    `admit_process_spawn` and prevent `spawn()` from ever executing in
    //    the retired workspace.
    let workspace_b_raw = fixture._temp.path().join("workspace-b-fence");
    fs::create_dir_all(&workspace_b_raw).unwrap();
    init_git_repo(&workspace_b_raw);
    let replacement = crate::test_support::test_app_state_with_workspace(&workspace_b_raw);
    let identity_b = Arc::new(WorkspaceIdentity::resolve(&workspace_b_raw).unwrap());
    let canonical_b = identity_b.canonical_path().to_path_buf();
    {
        let mut guard = replacement.workspace.lock().unwrap();
        let ws = guard.as_mut().unwrap();
        ws.path = canonical_b.clone();
        ws.adopted_identity = Some(identity_b);
        crate::workspace_runtime::write_origin_file_if_absent(
            &ws.metadata.root_path(),
            &canonical_b,
        );
    }

    let fence = fixture.state.projection_lock.lock().unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let spawned = Arc::new(AtomicBool::new(false));
    let spawned_worker = spawned.clone();
    let worker_state = fixture.state.clone();
    let worker_root = fixture.runtime_root.clone();
    let worker = std::thread::spawn(move || {
        let worker_runtime = TaskmasterRuntime::open_fixture(worker_root);
        let _ = started_tx.send(());
        let outcome: Result<Result<(), ()>, TaskmasterPrivacyBlockReason> = receipt
            .admit_process_spawn(&worker_state, &worker_runtime, move || {
                spawned_worker.store(true, Ordering::SeqCst);
                Ok(())
            });
        let _ = done_tx.send(outcome);
    });

    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // While `projection_lock` is held, `admit_process_spawn` must remain fenced.
    assert!(
        done_rx.recv_timeout(Duration::from_millis(80)).is_err(),
        "admit_process_spawn must block on projection_lock during workspace adoption"
    );
    assert!(!spawned.load(Ordering::SeqCst));

    // Swap active workspace under `projection_lock`, then release the fence.
    *fixture.state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();
    drop(fence);

    let outcome = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.join().unwrap();
    assert_eq!(
        outcome,
        Err(TaskmasterPrivacyBlockReason::ChangedRouteOrScope)
    );
    assert!(
        !spawned.load(Ordering::SeqCst),
        "retired workspace CLI must never spawn after workspace adoption completes"
    );
}

#[test]
fn admit_publication_serializes_result_publication_with_revocation() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let script = fixture.bin_dir.join("codex-stub");
    crate::test_support::write_test_executable(&script, "#!/bin/sh\nexit 0\n");
    fixture
        .state
        .brain_analysis
        .set_test_executable("codex", script);
    fixture.approve(Purpose::TaskmasterManual);

    let runtime = TaskmasterRuntime::open_fixture(fixture.runtime_root.clone());
    let receipt = prepare_brain_admission(&fixture.state, &runtime, Purpose::TaskmasterManual)
        .expect("approved receipt")
        .expect("privacy authority attached");

    let (in_publish_tx, in_publish_rx) = mpsc::channel();
    let (revoke_started_tx, revoke_started_rx) = mpsc::channel();
    let (revoke_done_tx, revoke_done_rx) = mpsc::channel();
    let fence_held = Arc::new(AtomicBool::new(false));
    let fence_probe = fence_held.clone();
    let state_probe = fixture.state.clone();
    let store_for_revoke = fixture.store.clone();
    let revoke_revision = fixture.store.inspect().unwrap().revision;

    let revoke_thread = std::thread::spawn(move || {
        in_publish_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let _ = revoke_started_tx.send(());
        // A revocation waits 100 ms for the lock and then fails. On a slow
        // computer the publication can hold it longer, so try again.
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let mut revoked = store_for_revoke.revoke_all(revoke_revision).is_ok();
        while !revoked && std::time::Instant::now() < deadline {
            revoked = store_for_revoke.revoke_all(revoke_revision).is_ok();
        }
        let _ = revoke_done_tx.send(revoked);
    });

    let published = receipt.admit_publication(&fixture.state, &runtime, || {
        fence_probe.store(
            state_probe.projection_lock.try_lock().is_err(),
            Ordering::SeqCst,
        );
        let _ = in_publish_tx.send(());
        let started = revoke_started_rx
            .recv_timeout(Duration::from_secs(2))
            .is_ok();
        // Wait briefly (under `RetainedRegistryLock`'s 100ms timeout) so
        // `revoke_all` enters the lock path and must block until publication
        // releases `Store::with_admission`.
        let completed_during_publish = revoke_done_rx
            .recv_timeout(Duration::from_millis(35))
            .is_ok();
        ("published", started, completed_during_publish)
    });
    let revoke_outcome = revoke_done_rx.recv_timeout(Duration::from_secs(2));
    revoke_thread.join().unwrap();

    assert_eq!(published, Ok(("published", true, false)));
    assert!(
        fence_held.load(Ordering::SeqCst),
        "projection_lock must remain held through result publication"
    );
    assert_eq!(
        revoke_outcome,
        Ok(true),
        "concurrent revocation should succeed once publication releases admission"
    );

    // Once revocation completes, any subsequent publication attempt with the
    // invalidated receipt must be discarded without invoking `publish`.
    let invoked = Arc::new(AtomicBool::new(false));
    let invoked_probe = invoked.clone();
    let after_revoke = receipt.admit_publication(&fixture.state, &runtime, move || {
        invoked_probe.store(true, Ordering::SeqCst);
        "stale"
    });
    assert_eq!(
        after_revoke,
        Err(TaskmasterPrivacyBlockReason::DiscardedAfterSend)
    );
    assert!(
        !invoked.load(Ordering::SeqCst),
        "invalidated receipt must never execute publication callback after revocation"
    );
}

#[derive(Clone, Copy)]
enum NativeSpawnBoundary {
    CancelBeforeSpawn,
    RetireBeforeSpawn,
    RetireAfterSpawn,
}

async fn wait_for_native_spawn_marker(marker: &Path, pid: u32, timeout: Duration) {
    tokio::time::timeout(timeout, async {
        loop {
            if let Ok(contents) = fs::read_to_string(marker) {
                if contents.trim().parse::<u32>() == Ok(pid) {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the exact fixture child must execute while the worker is paused");
}

async fn witness_native_spawn_boundary(boundary: NativeSpawnBoundary) {
    const WAIT: Duration = Duration::from_secs(15);
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), false);
    let root = &fixture.metadata_root;
    {
        let mut selected = fixture.state.workspace.lock().unwrap();
        selected.as_mut().unwrap().lease = Some(Arc::new(WorkspaceLease::acquire(root).unwrap()));
    }
    let script = fixture.bin_dir.join("native-spawn-witness");
    let marker = fixture.bin_dir.join("native-spawn-started");
    // Bash's timed read keeps the leader alive briefly without descendants.
    // EOF or the independent deadline also frees it if the test unwinds.
    crate::test_support::write_test_executable(
        &script,
        &format!(
            "#!/bin/bash\nprintf '%s\\n' \"$$\" > '{}'\nIFS= read -r -t 25 ignored || :\n",
            marker.display()
        ),
    );
    let manager = &fixture.state.brain_analysis;
    manager.set_test_executable("codex", script);
    fixture.approve(Purpose::TaskmasterManual);

    let (before, reached_before) = tokio::sync::oneshot::channel();
    let (resume_before, before_gate) = std::sync::mpsc::channel();
    let (after, mut reached_after) = tokio::sync::oneshot::channel();
    let (resume_after, after_gate) = std::sync::mpsc::channel();
    let (cleaned, cleanup) = tokio::sync::oneshot::channel();
    let mut submitted = manager.observe_native_spawn(TestNativeSpawnObserver {
        before: TestSpawnPause {
            reached: before,
            resume: before_gate,
        },
        after: TestSpawnPause {
            reached: after,
            resume: after_gate,
        },
        cleaned,
    });

    let admission = fixture.trigger_manual();
    assert_eq!(admission.outcome, "started");
    let task = submitted.try_recv().unwrap();
    tokio::time::timeout(WAIT, reached_before)
        .await
        .unwrap()
        .unwrap();
    assert!(manager
        .retention_preview_generation(&fixture.workspace, root)
        .is_none());
    assert!(!marker.exists());

    let spawned_before_abort = matches!(boundary, NativeSpawnBoundary::RetireAfterSpawn);
    if spawned_before_abort {
        resume_before.send(()).unwrap();
        let pid = tokio::time::timeout(WAIT, &mut reached_after)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .expect("native child must exist before handoff");
        wait_for_native_spawn_marker(&marker, pid, WAIT).await;
    }

    let store = BrainAnalysisStore::open(root);
    if !matches!(boundary, NativeSpawnBoundary::RetireBeforeSpawn) {
        let response = manager.cancel(&fixture.state, &fixture.workspace);
        assert!(response.cancelled);
        assert_eq!(response.run_id, admission.run_id);
        assert_eq!(
            store.load().unwrap().current_run.unwrap().state,
            BrainAnalysisRunState::Cancelled
        );
    }
    let report_before = fs::read(store.path()).unwrap();
    let graph = root.join("recommendations");
    assert_eq!(fs::read_dir(&graph).unwrap().count(), 0);

    let retired = if matches!(boundary, NativeSpawnBoundary::CancelBeforeSpawn) {
        None
    } else {
        let mut retired = fixture.state.workspace.lock().unwrap().take().unwrap();
        // Remove the workspace's own reference to isolate the registered run's lease.
        drop(retired.lease.take());
        let contention = WorkspaceLease::acquire(root)
            .err()
            .map(|error| error.kind());
        assert_eq!(contention, Some(std::io::ErrorKind::WouldBlock));
        Some(retired)
    };
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(manager
        .retention_preview_generation(&fixture.workspace, root)
        .is_some());
    if let Some(retired) = retired {
        manager.cancel_and_drain(&retired.path, retired.workflow_observations.instance_id());
        drop(retired);
        drop(
            WorkspaceLease::acquire(root)
                .expect("current code releases lease while worker is paused"),
        );
    }

    if !spawned_before_abort {
        resume_before.send(()).unwrap();
        let spawn = tokio::time::timeout(WAIT, reached_after)
            .await
            .unwrap()
            .unwrap();
        if matches!(boundary, NativeSpawnBoundary::RetireBeforeSpawn) {
            assert_eq!(
                spawn,
                Err(TaskmasterPrivacyBlockReason::ChangedRouteOrScope)
            );
            assert!(!marker.exists());
        } else {
            let pid = spawn
                .unwrap()
                .expect("current code launches after cancellation");
            wait_for_native_spawn_marker(&marker, pid, WAIT).await;
        }
    }

    resume_after.send(()).unwrap();
    tokio::time::timeout(WAIT, cleanup)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(fs::read(store.path()).unwrap() == report_before);
    assert_eq!(fs::read_dir(graph).unwrap().count(), 0);
    let selected = fixture.state.workspace.lock().unwrap().take();
    drop(selected);
    drop(WorkspaceLease::acquire(root).unwrap());
}

#[tokio::test(flavor = "current_thread")]
async fn native_spawn_witness_cancel_before_admission_can_still_launch() {
    witness_native_spawn_boundary(NativeSpawnBoundary::CancelBeforeSpawn).await;
}

#[tokio::test(flavor = "current_thread")]
async fn native_spawn_witness_retirement_before_admission_refuses_launch() {
    witness_native_spawn_boundary(NativeSpawnBoundary::RetireBeforeSpawn).await;
}

#[tokio::test(flavor = "current_thread")]
async fn native_spawn_witness_retirement_releases_custody_before_child_handoff() {
    witness_native_spawn_boundary(NativeSpawnBoundary::RetireAfterSpawn).await;
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires supported Homebrew Codex and public signed list, never starts a turn"]
fn verified_homebrew_review_for_both_brain_purposes() {
    check_homebrew_brain("codex", "codex", "gpt-5.4", Some("medium"), "Codex");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires Homebrew Claude Code and public catalog, never starts a turn"]
fn verified_homebrew_claude_brain() {
    check_homebrew_brain("claude-code", "claude", "claude-sonnet-4-6", None, "Claude");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn check_homebrew_brain(
    provider: &str,
    command: &str,
    model: &str,
    effort: Option<&str>,
    product: &str,
) {
    let fixture = BrainPrivacyFixture::new(provider, model, effort, true);
    let state = &fixture.state;
    state
        .brain_analysis
        .set_test_executable(provider, format!("/opt/homebrew/bin/{command}").into());
    let runtime = TaskmasterRuntime::open_fixture(fixture.runtime_root.clone());
    for purpose in [Purpose::TaskmasterManual, Purpose::TaskmasterBackground] {
        let exact = prepare_taskmaster_review(state, purpose).unwrap();
        assert_eq!(exact[format!("canTrust{product}Updates")], true);
        let review = super::review_taskmaster_policy(state, purpose, Some(provider)).unwrap();
        assert!(review[format!("verified{product}Version")].is_string());
        assert_eq!(review["disclosureVersion"], 3);
        let revision = serde_json::from_value(review["expectedRevision"].clone()).unwrap();
        let token = serde_json::from_value(review["reviewToken"].clone()).unwrap();
        let snapshot = approve_taskmaster_review(state, purpose, revision, token).unwrap();
        let preview = super::preview_taskmaster(state).unwrap();
        let (active, other) = if purpose == Purpose::TaskmasterManual {
            (
                format!("manual{product}Policy"),
                format!("background{product}Policy"),
            )
        } else {
            (
                format!("background{product}Policy"),
                format!("manual{product}Policy"),
            )
        };
        assert_eq!(preview[active], "verified");
        assert!(preview.get(other).is_none());
        let receipt = prepare_brain_admission(state, &runtime, purpose)
            .unwrap()
            .unwrap();
        assert_eq!(fixture.store.inspect().unwrap(), snapshot);
        let (_, exe) = receipt.resolved_cli_config_and_executable().unwrap();
        assert!(exe.invocation_path().starts_with("/private/tmp"));
        receipt
            .check_route_executable_current(state, &runtime)
            .unwrap();
        assert_eq!(
            receipt
                .admit_process_spawn(state, &runtime, || Ok::<_, ()>(7))
                .unwrap(),
            Ok(7)
        );
        assert_eq!(receipt.admit_publication(state, &runtime, || 8).unwrap(), 8);
        fixture
            .store
            .revoke_purpose(snapshot.revision, purpose)
            .unwrap();
        assert!(receipt
            .admit_publication(state, &runtime, || panic!("revoked"))
            .is_err());
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires supported Homebrew Codex and public signed list, never starts a turn"]
fn verified_homebrew_preview_shares_one_package() {
    let fixture = BrainPrivacyFixture::new("codex", "gpt-5.4", Some("medium"), true);
    let state = &fixture.state;
    state
        .brain_analysis
        .set_test_executable("codex", "/opt/homebrew/bin/codex".into());
    for purpose in [Purpose::TaskmasterManual, Purpose::TaskmasterBackground] {
        let exact = prepare_taskmaster_review(state, purpose).unwrap();
        assert_eq!(exact["canTrustCodexUpdates"], true);
        let review = super::review_taskmaster_policy(state, purpose, Some("codex")).unwrap();
        assert!(review["verifiedCodexVersion"].is_string());
        assert_eq!(review["disclosureVersion"], 3);
        let revision = serde_json::from_value(review["expectedRevision"].clone()).unwrap();
        let token = serde_json::from_value(review["reviewToken"].clone()).unwrap();
        approve_taskmaster_review(state, purpose, revision, token).unwrap();
    }
    let before = fixture.store.inspect().unwrap();
    let check = |expected_loads| {
        super::codex_policy::PACKAGE_LOADS.with(|loads| {
            loads.set(0);
            let preview = super::preview_taskmaster(state).unwrap();
            assert_eq!(loads.get(), expected_loads);
            preview
        })
    };
    let preview = check(1);
    assert_eq!(preview["manualAuthorization"], "authorized");
    assert_eq!(preview["backgroundAuthorization"], "authorized");
    assert_eq!(check(0), preview);
    assert_eq!(fixture.store.inspect().unwrap(), before);

    fixture
        .store
        .revoke_purpose(before.revision, Purpose::TaskmasterBackground)
        .unwrap();
    let remaining = check(0);
    assert_eq!(remaining["manualAuthorization"], "authorized");
    assert_eq!(remaining["backgroundAuthorization"], "missing");
    assert!(remaining.get("backgroundCodexPolicy").is_none());
}
