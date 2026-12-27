//! Deterministic 12-case model-free fault-injection oracle suite for ADR 0160 / #3881.
//!
//! Exercises every required positive and fault scenario offline (zero live provider
//! calls, credentials, or HTTP route activation), including durable `FailoverJournalStore`
//! crash/restart recovery and `#742`/`#744`/`#745` provenance compatibility.

use super::failover::{
    classify_cap_evidence, CapClassification, CapObservationInput, DeliveryChannelKind,
    DestinationReceiptV1, EagerCapProvenance, FailoverAttemptIdentity, FailoverBlockReason,
    FailoverError, FailoverGrantUnsigned, FailoverGrantV1, FailoverOperation,
    FailoverRecheckContext, FailoverSlotState, FailoverStateMachine,
};
use super::failover_journal::{FailoverJournalError, FailoverJournalStore};
use super::handover::HandoverAuthor;
use super::DEFAULT_RECEIPT_TIMEOUT_SECONDS;
use crate::capacity_state::CapacityState;
use crate::providers::ProviderEffectiveState;
use crate::session_types::UsageLimitEvidenceSource;
use crate::taskmaster::continuation_provenance::evaluation::{
    project_learning_observation, CriterionVerdict, EvaluatedCriterion,
    LearningDescriptiveMetadata, OverallResult,
};
use crate::taskmaster::continuation_provenance::report_stream::{
    AuthorizedFailoverTransition, FindingClassification, ReportEvidenceReference, ReportFinding,
    ReportStreamV2State, ResearchReportStreamKeyV2, ResearchReportV2Draft,
};
use crate::taskmaster::continuation_provenance::{ContinuationFence, ProvenanceError};
use serde_json::json;
use std::collections::BTreeSet;

fn hex64(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn sample_identity() -> FailoverAttemptIdentity {
    FailoverAttemptIdentity {
        workspace_id: "ws-failover-1".into(),
        run_id: "run-1".into(),
        plan_id: "plan-1".into(),
        plan_revision: 3,
        task_id: "task-1".into(),
        reservation_id: "res-1".into(),
        assignment_task_version: 1,
        initial_configuration_digest: hex64('a'),
        repository_binding_digest: hex64('b'),
        source_worktree_binding_digest: hex64('c'),
    }
}

fn new_machine(plan_max_failover_transfers: u8, configured_budget: u8) -> FailoverStateMachine {
    FailoverStateMachine::new(
        sample_identity(),
        "codex".into(),
        "cont-0".into(),
        "child-codex-0".into(),
        4,
        plan_max_failover_transfers,
        configured_budget,
    )
    .expect("machine init")
}

fn direct_cap_input(
    child_session_id: &str,
    active_launch_gen: u64,
    latched_at: u64,
    now: u64,
    session_only: bool,
) -> CapObservationInput {
    let mut cap_state = CapacityState {
        at_usage_limit_latched: true,
        session_only_latch: session_only,
        ..Default::default()
    };
    cap_state.record_output(12, 512);
    CapObservationInput::with_default_freshness(
        cap_state,
        false,
        Some(EagerCapProvenance {
            child_session_id: child_session_id.to_owned(),
            latched_at_unix_secs: latched_at,
            launch_generation: active_launch_gen,
            source: UsageLimitEvidenceSource::LineSnapshot,
            matched_pattern: "You've hit your usage limit".into(),
            session_only_latch: session_only,
        }),
        child_session_id,
        active_launch_gen,
        now,
    )
}

fn handover_envelope_bytes(
    machine: &FailoverStateMachine,
    handover_id: &str,
    summary_note: &str,
) -> Vec<u8> {
    let active = machine.active_session();
    let id = machine.identity();
    serde_json::to_vec(&json!({
        "schemaVersion": 1,
        "handoverId": handover_id,
        "sourceKind": "orchestrated_child",
        "sourceBinding": {
            "workspaceId": id.workspace_id,
            "predecessorSessionId": active.child_session_id,
            "predecessorContinuationIndex": active.continuation_index,
            "predecessorLaunchGeneration": active.launch_generation,
            "orchestrated": {
                "runId": id.run_id,
                "planId": id.plan_id,
                "planRevision": id.plan_revision,
                "taskId": id.task_id,
                "reservationId": id.reservation_id,
                "configurationDigest": active.configuration_digest,
            },
            "repositoryBindingDigest": id.repository_binding_digest,
            "sourceWorktreeBindingDigest": id.source_worktree_binding_digest,
            "branch": "feat/failover",
            "headCommit": hex64('d'),
        },
        "checkpointReason": "user_requested",
        "slots": {
            "objectiveAndCriteria": "Finish delayed refresh fix without touching unrelated edits.",
            "completedVerified": ["Reproduced failing delayed refresh test."],
            "decisions": ["Keep out-of-order response guard inside apply.cjs."],
            "triedAndFailed": ["Waiting an extra microtask still let stale version win."],
            "verificationEvidence": ["node --test refresh.cjs fails before fix."],
            "blockersRemaining": [summary_note],
            "nextSafeAction": "Compare plan versions before overwriting store.plan.",
            "artifactReferences": ["apply.cjs", "refresh.cjs"],
        }
    }))
    .unwrap()
}

fn make_grant(
    machine: &FailoverStateMachine,
    grant_id: &str,
    dest_harness: &str,
    dest_cfg_digest: &str,
    handover_id: &str,
    handover_digest: &str,
    sidecar_gen: u64,
    issued_at: u64,
    expires_at: u64,
    allow_session_only: bool,
) -> FailoverGrantV1 {
    let active = machine.active_session();
    let id = machine.identity();
    FailoverGrantV1::seal(FailoverGrantUnsigned {
        schema_version: 1,
        grant_id: grant_id.into(),
        workspace_id: id.workspace_id.clone(),
        run_id: id.run_id.clone(),
        plan_id: id.plan_id.clone(),
        plan_revision: id.plan_revision,
        task_id: id.task_id.clone(),
        reservation_id: id.reservation_id.clone(),
        assignment_task_version: id.assignment_task_version,
        sidecar_generation: sidecar_gen,
        repository_binding_digest: id.repository_binding_digest.clone(),
        source_worktree_binding_digest: id.source_worktree_binding_digest.clone(),
        source_continuation_index: active.continuation_index,
        source_child_session_id: active.child_session_id.clone(),
        source_launch_generation: active.launch_generation,
        source_harness_id: active.harness_id.clone(),
        source_configuration_digest: active.configuration_digest.clone(),
        destination_harness_id: dest_harness.into(),
        destination_configuration_digest: dest_cfg_digest.into(),
        reviewed_handover_id: handover_id.into(),
        reviewed_handover_digest: handover_digest.into(),
        allow_session_only_failover: allow_session_only,
        remaining_continuation_budget: machine.remaining_continuation_budget(),
        remaining_retry_limit: machine.remaining_retry_limit(),
        plan_max_failover_transfers: 1,
        issued_at_unix_secs: issued_at,
        expires_at_unix_secs: expires_at,
    })
    .expect("valid grant")
}

fn healthy_recheck_ctx(now: u64, sidecar_gen: u64) -> FailoverRecheckContext {
    let id = sample_identity();
    let perms: BTreeSet<String> = ["read_workspace", "edit_worktree", "run_tests"]
        .into_iter()
        .map(String::from)
        .collect();
    FailoverRecheckContext {
        workspace_id: id.workspace_id,
        repository_binding_digest: id.repository_binding_digest,
        source_worktree_binding_digest: id.source_worktree_binding_digest,
        plan_grant_active: true,
        run_cancelled: false,
        task_failed_or_blocked: false,
        current_task_version: id.assignment_task_version,
        sidecar_generation: sidecar_gen,
        live_child_ceiling: 4,
        other_live_children_and_reservations: 0,
        now_unix_secs: now,
        destination_enabled_and_detected: true,
        destination_provider_state: ProviderEffectiveState::Healthy,
        destination_capacity_check_pending: false,
        destination_adapter_qualified_3533: true,
        destination_permissions: perms.clone(),
        approved_role_permissions: perms,
        forwarded_source_credentials: Vec::new(),
        competing_live_session_or_cleanup: false,
        expected_branch_and_head_match: true,
    }
}

fn advance_to_quiescing(
    machine: &mut FailoverStateMachine,
    now: u64,
    handover_id: &str,
) -> (String, String) {
    let cap = direct_cap_input(
        &machine.active_session().child_session_id,
        machine.active_session().launch_generation,
        now - 5,
        now,
        false,
    );
    machine.observe_cap(&cap, true, false).unwrap().unwrap();
    let env = handover_envelope_bytes(machine, handover_id, "Codex hit direct usage limit.");
    let ho_receipt = machine
        .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
        .unwrap();
    let active_id = machine.active_session().child_session_id.clone();
    let active_gen = machine.active_session().launch_generation;
    machine
        .record_predecessor_exit_and_revoke(&active_id, active_gen)
        .unwrap();
    assert_eq!(machine.state(), &FailoverSlotState::Quiescing);
    (
        ho_receipt.handover_id.unwrap(),
        ho_receipt.handover_digest.unwrap(),
    )
}

#[test]
fn oracle_01_direct_cap_vs_inherited_stale_pending_and_session_only_signals() {
    let mut machine = new_machine(1, 2);
    let now = 1_766_820_000;

    // Inherited peer hint: ignored, state unchanged.
    let mut inherited = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    inherited.usage_limit_inherited = true;
    assert_eq!(
        classify_cap_evidence(&inherited),
        CapClassification::IgnoredInheritedOrAdvisory
    );
    assert_eq!(machine.observe_cap(&inherited, true, false).unwrap(), None);
    assert_eq!(machine.state(), &FailoverSlotState::Active);

    // Pending capacity check: ignored even when latched.
    let mut pending = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    pending.capacity_state.capacity_check_pending = true;
    assert_eq!(
        classify_cap_evidence(&pending),
        CapClassification::IgnoredPendingOrStale
    );
    assert_eq!(machine.observe_cap(&pending, true, false).unwrap(), None);

    // Unconfirmed post-input armed resume_scan_origin: ignored even when capacity_check_pending=false.
    let mut armed = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    assert!(armed.capacity_state.arm_recheck());
    assert!(!armed.capacity_state.capacity_check_pending);
    assert_eq!(
        classify_cap_evidence(&armed),
        CapClassification::IgnoredPendingOrStale
    );
    assert_eq!(machine.observe_cap(&armed, true, false).unwrap(), None);

    // Stale latch beyond freshness window or superseded launchGeneration: ignored.
    let stale = direct_cap_input("child-codex-0", 1, now - 3600, now, false);
    assert_eq!(
        classify_cap_evidence(&stale),
        CapClassification::IgnoredPendingOrStale
    );
    let mut wrong_gen = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    wrong_gen.active_launch_generation = 2;
    assert_eq!(
        classify_cap_evidence(&wrong_gen),
        CapClassification::IgnoredPendingOrStale
    );
    assert_eq!(machine.observe_cap(&wrong_gen, true, false).unwrap(), None);

    // Session-only cap pauses for manual review and blocks cross-tool grant unless disclosed.
    let session_only = direct_cap_input("child-codex-0", 1, now - 5, now, true);
    assert!(matches!(
        classify_cap_evidence(&session_only),
        CapClassification::SessionOnlyManualReview { .. }
    ));
    let mut m_so = new_machine(1, 2);
    m_so.observe_cap(&session_only, true, false)
        .unwrap()
        .unwrap();
    assert!(matches!(
        m_so.state(),
        FailoverSlotState::PausedOnCap {
            session_only: true,
            ..
        }
    ));
    let env = handover_envelope_bytes(&m_so, "ho-so", "Session-only cap");
    let ho = m_so
        .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
        .unwrap();
    m_so.record_predecessor_exit_and_revoke("child-codex-0", 1)
        .unwrap();
    let undiscolsed_grant = make_grant(
        &m_so,
        "fg-so",
        "claude-code",
        &hex64('e'),
        &ho.handover_id.unwrap(),
        &ho.handover_digest.unwrap(),
        4,
        now,
        now + 900,
        false,
    );
    let err = m_so
        .reserve_failover(
            &undiscolsed_grant,
            "cont-1",
            &healthy_recheck_ctx(now + 1, 4),
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(
        m_so.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::GrantRevokedOrDigestMismatch
        }
    );

    // Broad direct own-session cap pauses into PausedOnCap { session_only: false }.
    let direct = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    let receipt = machine.observe_cap(&direct, true, false).unwrap().unwrap();
    assert_eq!(receipt.operation, FailoverOperation::PauseOnCap);
    assert!(matches!(
        machine.state(),
        FailoverSlotState::PausedOnCap {
            session_only: false,
            ..
        }
    ));
}

#[test]
fn oracle_02_missing_grant_exited_capped_child_and_pre_reservation_idempotency_reset() {
    let mut machine = new_machine(1, 2);
    let now = 1_766_820_100;

    // Capped child exits immediately while in PausedOnCap before UserUi commits handover.
    let cap1 = direct_cap_input("child-codex-0", 1, now - 10, now, false);
    machine.observe_cap(&cap1, true, false).unwrap().unwrap();
    machine
        .record_predecessor_exit_and_revoke("child-codex-0", 1)
        .unwrap();
    assert!(machine.active_session().terminal_exit_observed);
    assert!(!machine.active_session().capabilities_active);

    // Exited child cannot cancel back to Active; exact native resume is required.
    assert_eq!(
        machine
            .cancel_pre_reservation_failover()
            .unwrap_err()
            .status_code(),
        409
    );

    // UserUi handover commit jumps directly PausedOnCap -> Quiescing (no deadlock!).
    let env1 = handover_envelope_bytes(&machine, "ho-1", "Immediate exit on cap");
    let ho1 = machine
        .commit_failover_handover(HandoverAuthor::User, &env1, 1, 1)
        .unwrap();
    assert_eq!(machine.state(), &FailoverSlotState::Quiescing);
    assert!(machine.pending_reservation().is_none());
    assert_eq!(
        machine
            .cancel_pre_reservation_failover()
            .unwrap_err()
            .status_code(),
        409
    );

    // Exact native resume must recheck live-child capacity, task state, task version,
    // and ownership/worktree bindings before restoring an exited child.
    let mut full_cap_ctx = healthy_recheck_ctx(now + 10, 4);
    full_cap_ctx.other_live_children_and_reservations = 4;
    assert_eq!(
        machine.authorize_exact_resume("child-codex-0", &full_cap_ctx),
        Err(FailoverError::CapacityExhausted)
    );
    let mut failed_task_ctx = healthy_recheck_ctx(now + 10, 4);
    failed_task_ctx.task_failed_or_blocked = true;
    assert_eq!(
        machine
            .authorize_exact_resume("child-codex-0", &failed_task_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    let mut drifted_ver_ctx = healthy_recheck_ctx(now + 10, 4);
    drifted_ver_ctx.current_task_version = 2;
    assert_eq!(
        machine
            .authorize_exact_resume("child-codex-0", &drifted_ver_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    let mut drifted_wt_ctx = healthy_recheck_ctx(now + 10, 4);
    drifted_wt_ctx.source_worktree_binding_digest = hex64('9');
    assert!(matches!(
        machine.authorize_exact_resume("child-codex-0", &drifted_wt_ctx),
        Err(FailoverError::OwnershipConflict(_))
    ));
    assert_eq!(machine.state(), &FailoverSlotState::Quiescing);
    assert!(machine.active_session().terminal_exit_observed);

    // Without a grant, no destination spawns; exact native resume before reservation restores Active
    // and atomically clears unconsumed PauseOnCap/CommitFailoverHandover entries for slot 0.
    let resumed = machine
        .authorize_exact_resume("child-codex-0", &healthy_recheck_ctx(now + 10, 4))
        .unwrap();
    assert_eq!(resumed.launch_generation, 2);
    assert_eq!(machine.state(), &FailoverSlotState::Active);

    // Stale generation-1 cap observation and stale generation-1 exit callback are rejected/ignored
    // without pausing or revoking the resumed generation-2 session.
    assert_eq!(machine.observe_cap(&cap1, true, false).unwrap(), None);
    assert_eq!(machine.state(), &FailoverSlotState::Active);
    assert_eq!(
        machine
            .record_predecessor_exit_and_revoke("child-codex-0", 1)
            .unwrap_err()
            .status_code(),
        409
    );
    assert!(machine.active_session().capabilities_active);

    // A later cap and replacement handover on the same slot 0 succeed cleanly!
    let cap2 = direct_cap_input("child-codex-0", 2, now + 60, now + 65, false);
    machine.observe_cap(&cap2, true, false).unwrap().unwrap();
    let env2 = handover_envelope_bytes(&machine, "ho-2", "Second cap after exact resume");
    let ho2 = machine
        .commit_failover_handover(HandoverAuthor::User, &env2, 1, 1)
        .unwrap();
    assert_ne!(ho1.handover_digest, ho2.handover_digest);
    assert_eq!(machine.state(), &FailoverSlotState::HandoverCommitted);

    // Pre-reservation operator cancel while child is live restores Active and clears unconsumed entries.
    machine.cancel_pre_reservation_failover().unwrap();
    assert_eq!(machine.state(), &FailoverSlotState::Active);
    let cap3 = direct_cap_input("child-codex-0", 2, now + 120, now + 125, false);
    machine.observe_cap(&cap3, true, false).unwrap().unwrap();
    let env3 = handover_envelope_bytes(&machine, "ho-3", "Third cap after cancel");
    machine
        .commit_failover_handover(HandoverAuthor::User, &env3, 1, 1)
        .unwrap();
    assert_eq!(machine.state(), &FailoverSlotState::HandoverCommitted);
    assert!(machine.audit_log().len() >= 6);
}

#[test]
fn oracle_03_valid_failover_post_failover_continuation_and_provenance_learning_exclusion() {
    let mut machine = new_machine(1, 3);
    let now = 1_766_820_200;
    let claude_cfg = hex64('e');

    // Register one path-backed and one artifact-only candidate on slot 0 before failover.
    machine
        .register_path_backed_candidate("cand-path-0", "child-codex-0", 1)
        .unwrap();
    machine
        .register_artifact_only_candidate("cand-art-0", "child-codex-0", 1)
        .unwrap();

    let (ho_id, ho_digest) = advance_to_quiescing(&mut machine, now, "ho-valid");
    let grant = make_grant(
        &machine,
        "fg-valid-1",
        "claude-code",
        &claude_cfg,
        &ho_id,
        &ho_digest,
        4,
        now,
        now + 900,
        false,
    );
    machine.register_unconsumed_grant(&grant);

    let res_receipt = machine
        .reserve_failover(&grant, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    assert_eq!(res_receipt.operation, FailoverOperation::ReserveFailover);
    assert_eq!(machine.state(), &FailoverSlotState::FailoverReserved);
    assert!(machine.session_at(0).unwrap().resume_forbidden);
    assert!(machine.is_path_backed_candidate_superseded("cand-path-0"));
    assert!(machine.is_artifact_only_candidate_preserved("cand-art-0"));

    // Permanent predecessor fencing: exact resume of slot 0 is now permanently forbidden.
    assert_eq!(
        machine.authorize_exact_resume("child-codex-0", &healthy_recheck_ctx(now + 2, 4)),
        Err(FailoverError::PredecessorResumeForbidden)
    );

    let deadline = machine
        .record_destination_spawn_and_delivery(
            "child-claude-1",
            1,
            4,
            now + 2,
            DEFAULT_RECEIPT_TIMEOUT_SECONDS,
        )
        .unwrap();
    assert_eq!(deadline, now + 2 + DEFAULT_RECEIPT_TIMEOUT_SECONDS);
    // Capabilities must remain INACTIVE while awaiting destination receipt.
    assert_eq!(
        machine.validate_active_producer("child-claude-1", 1),
        Err(FailoverError::Unauthorized(
            "producer capabilities are inactive during failover reservation, receipt wait, or blocked recovery"
        ))
    );

    let dest_receipt = DestinationReceiptV1 {
        reservation_id: "res-1".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        child_session_id: "child-claude-1".into(),
        launch_generation: 1,
        handover_id: ho_id,
        handover_digest: ho_digest,
        destination_harness_id: "claude-code".into(),
        destination_configuration_digest: claude_cfg.clone(),
        channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
        received_at_unix_secs: now + 5,
    };
    let confirmed = machine
        .confirm_destination_receipt(&dest_receipt, now + 5)
        .unwrap();
    assert_eq!(
        confirmed.operation,
        FailoverOperation::ConfirmDestinationReceipt
    );
    assert_eq!(machine.state(), &FailoverSlotState::SuccessorActive);
    assert_eq!(machine.current_index(), 1);
    assert_eq!(machine.remaining_continuation_budget(), 2);
    assert_eq!(machine.remaining_retry_limit(), 0);
    assert!(machine.mixed_tool_failover());
    assert!(!machine.dependency_advanced());
    assert_eq!(machine.validate_active_producer("child-claude-1", 1), Ok(1));

    // Replaying slot 0's cap observation (same launch_generation = 1, different child_session_id)
    // after failover MUST be ignored so it never pauses the healthy Claude successor.
    let stale_predecessor_cap = direct_cap_input("child-codex-0", 1, now - 5, now + 6, false);
    assert_eq!(
        machine
            .observe_cap(&stale_predecessor_cap, true, false)
            .unwrap(),
        None
    );
    assert_eq!(machine.state(), &FailoverSlotState::SuccessorActive);

    // Post-failover same-tool continuation: Codex slot 0 -> Claude slot 1 -> Claude slot 2,
    // requiring observed predecessor exit before advancing, superseding slot-1 path-backed
    // candidates, and rejecting launchGeneration == 0.
    machine
        .register_path_backed_candidate("cand-path-1", "child-claude-1", 1)
        .unwrap();
    // Advancing while Claude slot 1 is still live fails closed (no fabricated quiescence).
    let cont_ctx = healthy_recheck_ctx(now + 10, 4);
    assert_eq!(
        machine
            .record_same_tool_continuation_after_failover("cont-2", "child-claude-2", 1, &cont_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(machine.occupied_capacity_slots(), 1);
    machine
        .record_predecessor_exit_and_revoke("child-claude-1", 1)
        .unwrap();
    // Capacity ceiling exhaustion, plan revocation, and ownership drift must block post-failover continuation.
    let mut full_cont_ctx = cont_ctx.clone();
    full_cont_ctx.other_live_children_and_reservations = 4;
    assert_eq!(
        machine
            .record_same_tool_continuation_after_failover(
                "cont-2",
                "child-claude-2",
                1,
                &full_cont_ctx,
            )
            .unwrap_err(),
        FailoverError::CapacityExhausted
    );
    let mut revoked_cont_ctx = cont_ctx.clone();
    revoked_cont_ctx.plan_grant_active = false;
    assert_eq!(
        machine
            .record_same_tool_continuation_after_failover(
                "cont-2",
                "child-claude-2",
                1,
                &revoked_cont_ctx,
            )
            .unwrap_err(),
        FailoverError::PlanRevokedOrCancelled
    );
    let mut drifted_cont_ctx = cont_ctx.clone();
    drifted_cont_ctx.source_worktree_binding_digest = hex64('8');
    assert!(matches!(
        machine.record_same_tool_continuation_after_failover(
            "cont-2",
            "child-claude-2",
            1,
            &drifted_cont_ctx,
        ),
        Err(FailoverError::OwnershipConflict(_))
    ));
    assert_eq!(
        machine
            .record_same_tool_continuation_after_failover("cont-2", "child-claude-2", 0, &cont_ctx)
            .unwrap_err()
            .status_code(),
        400
    );
    let slot2 = machine
        .record_same_tool_continuation_after_failover("cont-2", "child-claude-2", 1, &cont_ctx)
        .unwrap();
    assert_eq!(slot2.continuation_index, 2);
    assert_eq!(slot2.harness_id, "claude-code");
    assert_eq!(slot2.configuration_digest, claude_cfg);
    assert_eq!(
        slot2.effective_failover_grant_id.as_deref(),
        Some("fg-valid-1")
    );
    assert!(machine.is_path_backed_candidate_superseded("cand-path-1"));

    // Verify #742 report stream acceptance on slot 1 (failover) AND slot 2 (same-tool continuation)
    // anchored on initial Codex configurationDigest, plus unauthorized digest rejection.
    let sidecar_gen = hex64('1');
    let stream_key = ResearchReportStreamKeyV2 {
        workspace_id: "ws-failover-1".into(),
        run_id: "run-1".into(),
        plan_id: "plan-1".into(),
        plan_revision: 3,
        task_id: "task-1".into(),
        reservation_id: "res-1".into(),
        configuration_digest: hex64('a'),
    };
    let mut stream = ReportStreamV2State::new(stream_key.clone(), vec!["Q1".into()]).unwrap();
    let mut fence = ContinuationFence::new("child-codex-0", hex64('2'), &sidecar_gen).unwrap();
    let p1 = fence
        .rotate_failover("child-claude-1", hex64('3'), &claude_cfg, "fg-valid-1")
        .unwrap();
    stream
        .register_failover_transition(AuthorizedFailoverTransition {
            continuation_index: 1,
            producer_configuration_digest: claude_cfg.clone(),
            failover_grant_id: "fg-valid-1".into(),
        })
        .unwrap();

    let draft1 = ResearchReportV2Draft {
        report_id: "rep-1".into(),
        report_version: 1,
        question_ids: vec!["Q1".into()],
        findings: vec![ReportFinding {
            question_ids: vec!["Q1".into()],
            answer: "Claude slot 1 verified fix".into(),
            evidence_reference_ids: vec!["ref-1".into()],
            classification: FindingClassification::Established,
        }],
        uncertainties: vec![],
        blockers: vec![],
        evidence_references: vec![ReportEvidenceReference::File {
            id: "ref-1".into(),
            path: "apply.cjs".into(),
            revision: hex64('d'),
            location: "L10-L25".into(),
            excerpt_digest: hex64('f'),
        }],
        recommendations: vec![],
        limitations: vec![],
    };
    let r1 = stream
        .submit_child_report(&fence, &p1, &sidecar_gen, "idem-1", None, &draft1)
        .unwrap();
    assert_eq!(
        r1.report.producer_configuration_digest.as_deref(),
        Some(claude_cfg.as_str())
    );
    assert_eq!(r1.report.failover_grant_id.as_deref(), Some("fg-valid-1"));

    // Same-tool rotation to slot 2 inherits Claude's effective digest & grant ID.
    let p2 = fence.rotate("child-claude-2", hex64('4')).unwrap();
    assert_eq!(
        p2.producer_configuration_digest.as_deref(),
        Some(claude_cfg.as_str())
    );
    assert_eq!(p2.failover_grant_id.as_deref(), Some("fg-valid-1"));
    let mut draft2 = draft1.clone();
    draft2.report_version = 2;
    let r2 = stream
        .submit_child_report(&fence, &p2, &sidecar_gen, "idem-2", Some(&r1.head), &draft2)
        .unwrap();
    assert_eq!(r2.report.continuation_index, 2);
    assert_eq!(
        r2.report.producer_configuration_digest.as_deref(),
        Some(claude_cfg.as_str())
    );

    // Unauthorized digest on a stream without transition fails closed with Conflict.
    let mut unauth_stream = ReportStreamV2State::new(stream_key, vec!["Q1".into()]).unwrap();
    let err = unauth_stream
        .submit_child_report(&fence, &p2, &sidecar_gen, "idem-bad", None, &draft1)
        .unwrap_err();
    assert!(matches!(err, ProvenanceError::Conflict(_)));

    // Verify #745 learning projection excludes mixedToolFailover from single-config attribution.
    let eval_identity =
        crate::taskmaster::continuation_provenance::evaluation::ChildAssignmentIdentity {
            kind: "child".into(),
            workspace_id: "ws-failover-1".into(),
            run_id: "run-1".into(),
            plan_id: "plan-1".into(),
            plan_revision: 3,
            task_id: "task-1".into(),
            task_version: 1,
            reservation_id: "res-1".into(),
            parent_session_id: "parent-1".into(),
            child_session_id: "child-codex-0".into(),
            configuration_id: "role-codex".into(),
            configuration_digest: hex64('a'),
        };
    let criteria = vec![EvaluatedCriterion {
        criterion_id: "C1".into(),
        required: true,
        verdict: CriterionVerdict::Satisfied,
    }];
    let projected = project_learning_observation(
        eval_identity,
        1,
        &criteria,
        Some(3),
        LearningDescriptiveMetadata {
            continuation_count: 2,
            elapsed_milliseconds: Some(12_000),
            cost_micro_usd: Some(25_000),
            mixed_tool_failover: machine.mixed_tool_failover(),
        },
    )
    .unwrap();
    assert_eq!(
        projected.scoring.overall_result,
        OverallResult::MeetsRequirements
    );
    assert!(projected.descriptive_metadata.mixed_tool_failover);
    assert!(!projected.scoring.eligible_for_learning);
}

#[test]
fn oracle_04_revoked_expired_or_restarted_grant_fails_closed() {
    let now = 1_766_820_300;

    // 4a: Explicitly revoked grant fails closed.
    let mut m1 = new_machine(1, 2);
    let (ho_id, ho_digest) = advance_to_quiescing(&mut m1, now, "ho-rev");
    let grant = make_grant(
        &m1,
        "fg-rev-1",
        "claude-code",
        &hex64('e'),
        &ho_id,
        &ho_digest,
        4,
        now,
        now + 900,
        false,
    );
    m1.register_unconsumed_grant(&grant);
    m1.revoke_grant("fg-rev-1");
    let err = m1
        .reserve_failover(&grant, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(
        m1.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::GrantRevokedOrDigestMismatch
        }
    );

    // 4b: Expired grant TTL fails closed.
    let mut m2 = new_machine(1, 2);
    let (ho_id2, ho_digest2) = advance_to_quiescing(&mut m2, now, "ho-exp");
    let exp_grant = make_grant(
        &m2,
        "fg-exp-1",
        "claude-code",
        &hex64('e'),
        &ho_id2,
        &ho_digest2,
        4,
        now,
        now + 60,
        false,
    );
    let err2 = m2
        .reserve_failover(&exp_grant, "cont-1", &healthy_recheck_ctx(now + 61, 4))
        .unwrap_err();
    assert_eq!(err2.status_code(), 409);

    // 4c: Sidecar generation mismatch (restart invalidated grant) fails closed.
    let mut m3 = new_machine(1, 2);
    let (ho_id3, ho_digest3) = advance_to_quiescing(&mut m3, now, "ho-gen");
    let gen_grant = make_grant(
        &m3,
        "fg-gen-1",
        "claude-code",
        &hex64('e'),
        &ho_id3,
        &ho_digest3,
        4,
        now,
        now + 900,
        false,
    );
    let err3 = m3
        .reserve_failover(&gen_grant, "cont-1", &healthy_recheck_ctx(now + 1, 5))
        .unwrap_err();
    assert_eq!(err3.status_code(), 409);

    // 4d: Plan grant revoked / run cancelled fails closed.
    let mut m4 = new_machine(1, 2);
    let (ho_id4, ho_digest4) = advance_to_quiescing(&mut m4, now, "ho-plan");
    let plan_grant = make_grant(
        &m4,
        "fg-plan-1",
        "claude-code",
        &hex64('e'),
        &ho_id4,
        &ho_digest4,
        4,
        now,
        now + 900,
        false,
    );
    let mut ctx = healthy_recheck_ctx(now + 1, 4);
    ctx.plan_grant_active = false;
    assert_eq!(
        m4.reserve_failover(&plan_grant, "cont-1", &ctx),
        Err(FailoverError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        m4.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::PlanRevokedOrCancelled
        }
    );
}

#[test]
fn oracle_05_changed_handover_digest_fails_closed_into_blocked() {
    let mut machine = new_machine(1, 2);
    let now = 1_766_820_400;
    let (ho_id, _ho_digest) = advance_to_quiescing(&mut machine, now, "ho-d2");

    // Grant bound to stale/different handover digest D1 instead of committed D2.
    let wrong_digest_grant = make_grant(
        &machine,
        "fg-stale-d1",
        "claude-code",
        &hex64('e'),
        &ho_id,
        &hex64('f'),
        4,
        now,
        now + 900,
        false,
    );
    let err = machine
        .reserve_failover(
            &wrong_digest_grant,
            "cont-1",
            &healthy_recheck_ctx(now + 1, 4),
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::GrantRevokedOrDigestMismatch
        }
    );
    assert!(machine.pending_reservation().is_none());
    assert_eq!(machine.failover_count(), 0);
}

#[test]
fn oracle_06_both_tools_capped_or_unhealthy_destination_stops_without_looping() {
    let now = 1_766_820_500;
    let bad_states = [
        (true, ProviderEffectiveState::Capped, false),
        (true, ProviderEffectiveState::Disabled, false),
        (true, ProviderEffectiveState::Degraded, false),
        (true, ProviderEffectiveState::Unknown, false),
        (true, ProviderEffectiveState::Healthy, true), // checking_capacity pending
        (false, ProviderEffectiveState::Healthy, false), // not enabled/detected
    ];
    for (idx, (enabled, provider_state, check_pending)) in bad_states.into_iter().enumerate() {
        let mut machine = new_machine(1, 2);
        let (ho_id, ho_digest) =
            advance_to_quiescing(&mut machine, now, &format!("ho-unhealthy-{idx}"));
        let grant = make_grant(
            &machine,
            &format!("fg-unhealthy-{idx}"),
            "claude-code",
            &hex64('e'),
            &ho_id,
            &ho_digest,
            4,
            now,
            now + 900,
            false,
        );
        let mut ctx = healthy_recheck_ctx(now + 1, 4);
        ctx.destination_enabled_and_detected = enabled;
        ctx.destination_provider_state = provider_state;
        ctx.destination_capacity_check_pending = check_pending;
        let err = machine
            .reserve_failover(&grant, "cont-1", &ctx)
            .unwrap_err();
        assert_eq!(err.status_code(), 409);
        assert_eq!(
            machine.state(),
            &FailoverSlotState::Blocked {
                reason: FailoverBlockReason::DestinationUnavailableOrCapped
            }
        );
        assert!(machine.pending_reservation().is_none());
        assert_eq!(machine.failover_count(), 0);
    }
}

#[test]
fn oracle_07_tool_switch_loop_prevention_and_budget_cap() {
    let now = 1_766_820_600;
    // Allow 2 transfers in plan policy, plus test maxContinuations=0 compatibility on a second machine.
    let mut machine = new_machine(2, 3);
    let claude_cfg = hex64('e');

    // Hop 1: codex (slot 0) -> claude-code (slot 1).
    let (ho1_id, ho1_digest) = advance_to_quiescing(&mut machine, now, "ho-hop1");
    let mut grant1_unsigned = make_grant(
        &machine,
        "fg-hop1",
        "claude-code",
        &claude_cfg,
        &ho1_id,
        &ho1_digest,
        4,
        now,
        now + 900,
        false,
    )
    .unsigned();
    grant1_unsigned.plan_max_failover_transfers = 2;
    let grant1 = FailoverGrantV1::seal(grant1_unsigned).unwrap();
    machine
        .reserve_failover(&grant1, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    machine
        .record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();
    machine
        .confirm_destination_receipt(
            &DestinationReceiptV1 {
                reservation_id: "res-1".into(),
                continuation_index: 1,
                continuation_id: "cont-1".into(),
                child_session_id: "child-claude-1".into(),
                launch_generation: 1,
                handover_id: ho1_id,
                handover_digest: ho1_digest,
                destination_harness_id: "claude-code".into(),
                destination_configuration_digest: claude_cfg.clone(),
                channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
                received_at_unix_secs: now + 3,
            },
            now + 3,
        )
        .unwrap();

    // Hop 2 attempts to ping-pong back claude-code -> codex (already in visitedHarnesses!):
    let (ho2_id, ho2_digest) = advance_to_quiescing(&mut machine, now + 40, "ho-hop2");
    let mut ping_pong_unsigned = make_grant(
        &machine,
        "fg-hop2-loop",
        "codex",
        &hex64('a'),
        &ho2_id,
        &ho2_digest,
        4,
        now + 40,
        now + 940,
        false,
    )
    .unsigned();
    ping_pong_unsigned.plan_max_failover_transfers = 2;
    let ping_pong_grant = FailoverGrantV1::seal(ping_pong_unsigned).unwrap();
    let err = machine
        .reserve_failover(
            &ping_pong_grant,
            "cont-2",
            &healthy_recheck_ctx(now + 41, 4),
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::LoopOrBudgetExhausted
        }
    );
    assert_eq!(machine.failover_count(), 1);
    assert!(machine.visited_harnesses().contains("codex"));
    assert!(machine.visited_harnesses().contains("claude-code"));

    // maxContinuations = 0 task still admits explicit failover slot 0 -> 1 under HARD_MAX_CONTINUATIONS,
    // then blocks any second failover once plan_max_failover_transfers = 1 is exhausted (even targeting
    // an unvisited third harness like "gemini").
    let mut zero_cont_machine = new_machine(1, 0);
    assert_eq!(zero_cont_machine.remaining_continuation_budget(), 1);
    let (hz_id, hz_digest) = advance_to_quiescing(&mut zero_cont_machine, now, "ho-zero");
    let gz = make_grant(
        &zero_cont_machine,
        "fg-zero",
        "claude-code",
        &claude_cfg,
        &hz_id,
        &hz_digest,
        4,
        now,
        now + 900,
        false,
    );
    zero_cont_machine
        .reserve_failover(&gz, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    assert_eq!(zero_cont_machine.remaining_continuation_budget(), 0);
    zero_cont_machine
        .record_destination_spawn_and_delivery("child-claude-z1", 1, 4, now + 2, 30)
        .unwrap();
    zero_cont_machine
        .confirm_destination_receipt(
            &DestinationReceiptV1 {
                reservation_id: "res-1".into(),
                continuation_index: 1,
                continuation_id: "cont-1".into(),
                child_session_id: "child-claude-z1".into(),
                launch_generation: 1,
                handover_id: hz_id,
                handover_digest: hz_digest,
                destination_harness_id: "claude-code".into(),
                destination_configuration_digest: claude_cfg.clone(),
                channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
                received_at_unix_secs: now + 3,
            },
            now + 3,
        )
        .unwrap();

    // Voluntary same-tool continuation remains disallowed when maxContinuations = 0.
    let mut zero_two_transfers = new_machine(2, 0);
    let (h2_id, h2_dig) = advance_to_quiescing(&mut zero_two_transfers, now, "ho-zero2");
    let mut g2_unsigned = make_grant(
        &zero_two_transfers,
        "fg-zero2",
        "claude-code",
        &claude_cfg,
        &h2_id,
        &h2_dig,
        4,
        now,
        now + 900,
        false,
    )
    .unsigned();
    g2_unsigned.plan_max_failover_transfers = 2;
    let g2 = FailoverGrantV1::seal(g2_unsigned).unwrap();
    zero_two_transfers
        .reserve_failover(&g2, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    zero_two_transfers
        .record_destination_spawn_and_delivery("child-claude-z2", 1, 4, now + 2, 30)
        .unwrap();
    zero_two_transfers
        .confirm_destination_receipt(
            &DestinationReceiptV1 {
                reservation_id: "res-1".into(),
                continuation_index: 1,
                continuation_id: "cont-1".into(),
                child_session_id: "child-claude-z2".into(),
                launch_generation: 1,
                handover_id: h2_id,
                handover_digest: h2_dig,
                destination_harness_id: "claude-code".into(),
                destination_configuration_digest: claude_cfg.clone(),
                channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
                received_at_unix_secs: now + 3,
            },
            now + 3,
        )
        .unwrap();
    zero_two_transfers
        .record_predecessor_exit_and_revoke("child-claude-z2", 1)
        .unwrap();
    assert_eq!(
        zero_two_transfers
            .record_same_tool_continuation_after_failover(
                "cont-2",
                "child-claude-z2b",
                1,
                &healthy_recheck_ctx(now + 10, 4),
            )
            .unwrap_err()
            .status_code(),
        409
    );

    // Exhausted plan_max_failover_transfers = 1 blocks a second failover to unvisited "gemini".
    let (hz2_id, hz2_digest) = advance_to_quiescing(&mut zero_cont_machine, now + 40, "ho-zero-2");
    let gemini_cfg = hex64('9');
    let mut gz2_unsigned = FailoverGrantUnsigned {
        schema_version: 1,
        grant_id: "fg-zero-2".into(),
        workspace_id: "ws-failover-1".into(),
        run_id: "run-1".into(),
        plan_id: "plan-1".into(),
        plan_revision: 3,
        task_id: "task-1".into(),
        reservation_id: "res-1".into(),
        assignment_task_version: 1,
        repository_binding_digest: hex64('b'),
        source_worktree_binding_digest: hex64('c'),
        source_continuation_index: 1,
        source_child_session_id: "child-claude-z1".into(),
        source_launch_generation: 1,
        source_harness_id: "claude-code".into(),
        source_configuration_digest: claude_cfg.clone(),
        destination_harness_id: "gemini".into(),
        destination_configuration_digest: gemini_cfg.clone(),
        reviewed_handover_id: hz2_id,
        reviewed_handover_digest: hz2_digest,
        remaining_continuation_budget: 1,
        remaining_retry_limit: 0,
        plan_max_failover_transfers: 1,
        sidecar_generation: 4,
        allow_session_only_failover: false,
        issued_at_unix_secs: now + 40,
        expires_at_unix_secs: now + 940,
    };
    let gz2 = FailoverGrantV1::seal(gz2_unsigned.clone()).unwrap();
    let err_exhausted = zero_cont_machine
        .reserve_failover(&gz2, "cont-2", &healthy_recheck_ctx(now + 41, 4))
        .unwrap_err();
    assert_eq!(err_exhausted.status_code(), 409);
    assert_eq!(
        zero_cont_machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::LoopOrBudgetExhausted
        }
    );

    // Reaching HARD_MAX_CONTINUATIONS = 4 (1 failover + 3 same-tool continuations) blocks further failover.
    let mut cap4_machine = new_machine(2, 4);
    let (hc1_id, hc1_dig) = advance_to_quiescing(&mut cap4_machine, now, "ho-cap4-1");
    let mut gc1_unsigned = make_grant(
        &cap4_machine,
        "fg-cap4-1",
        "claude-code",
        &claude_cfg,
        &hc1_id,
        &hc1_dig,
        4,
        now,
        now + 900,
        false,
    )
    .unsigned();
    gc1_unsigned.plan_max_failover_transfers = 2;
    let gc1 = FailoverGrantV1::seal(gc1_unsigned).unwrap();
    cap4_machine
        .reserve_failover(&gc1, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    cap4_machine
        .record_destination_spawn_and_delivery("child-c4-1", 1, 4, now + 2, 30)
        .unwrap();
    cap4_machine
        .confirm_destination_receipt(
            &DestinationReceiptV1 {
                reservation_id: "res-1".into(),
                continuation_index: 1,
                continuation_id: "cont-1".into(),
                child_session_id: "child-c4-1".into(),
                launch_generation: 1,
                handover_id: hc1_id,
                handover_digest: hc1_dig,
                destination_harness_id: "claude-code".into(),
                destination_configuration_digest: claude_cfg,
                channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
                received_at_unix_secs: now + 3,
            },
            now + 3,
        )
        .unwrap();
    let cap4_ctx = healthy_recheck_ctx(now + 10, 4);
    cap4_machine
        .record_predecessor_exit_and_revoke("child-c4-1", 1)
        .unwrap();
    cap4_machine
        .record_same_tool_continuation_after_failover("cont-2", "child-c4-2", 1, &cap4_ctx)
        .unwrap();
    cap4_machine
        .record_predecessor_exit_and_revoke("child-c4-2", 1)
        .unwrap();
    cap4_machine
        .record_same_tool_continuation_after_failover("cont-3", "child-c4-3", 1, &cap4_ctx)
        .unwrap();
    cap4_machine
        .record_predecessor_exit_and_revoke("child-c4-3", 1)
        .unwrap();
    cap4_machine
        .record_same_tool_continuation_after_failover("cont-4", "child-c4-4", 1, &cap4_ctx)
        .unwrap();
    assert_eq!(cap4_machine.current_index(), 4);
    assert_eq!(cap4_machine.remaining_continuation_budget(), 0);
    // Slot 4 (HARD_MAX_CONTINUATIONS = 4) is a valid terminal slot that persists and reloads cleanly.
    let cap4_dir = tempfile::tempdir().unwrap();
    let cap4_store = FailoverJournalStore::new(cap4_dir.path().join("cap4.json"));
    cap4_store.save(&cap4_machine).unwrap();
    assert_eq!(cap4_store.load().unwrap(), cap4_machine);
    // Attempting a 5th slot at HARD_MAX_CONTINUATIONS = 4 is rejected at grant sealing and same-tool rotation.
    cap4_machine
        .record_predecessor_exit_and_revoke("child-c4-4", 1)
        .unwrap();
    assert_eq!(
        cap4_machine
            .record_same_tool_continuation_after_failover("cont-5", "child-c4-5", 1, &cap4_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    gz2_unsigned.source_continuation_index = 4;
    let err_cap4 = FailoverGrantV1::seal(gz2_unsigned).unwrap_err();
    assert_eq!(err_cap4.status_code(), 409);
    assert!(matches!(err_cap4, FailoverError::LoopOrBudgetExhausted(_)));
}

#[test]
fn oracle_08_receipt_timeout_zero_pre_receipt_capabilities_and_late_receipt_rejection() {
    let mut machine = new_machine(1, 2);
    let now = 1_766_820_700;
    let claude_cfg = hex64('e');
    let (ho_id, ho_digest) = advance_to_quiescing(&mut machine, now, "ho-timeout");
    let grant = make_grant(
        &machine,
        "fg-timeout",
        "claude-code",
        &claude_cfg,
        &ho_id,
        &ho_digest,
        4,
        now,
        now + 900,
        false,
    );
    machine
        .reserve_failover(&grant, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    let deadline = machine
        .record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();

    // Destination holds zero active capabilities before receipt.
    assert!(machine
        .validate_active_producer("child-claude-1", 1)
        .is_err());

    // Deadline expires -> Blocked(FailoverReceiptTimeout), termination required, slot occupied.
    assert!(machine.handle_receipt_timeout(deadline + 1));
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::FailoverReceiptTimeout
        }
    );
    assert!(machine.unverified_destination_termination_required());
    assert!(machine.session_at(0).unwrap().resume_forbidden);
    assert!(machine.occupied_capacity_slots() >= 1);
    assert!(!machine.mixed_tool_failover());

    // Late receipt after timeout MUST be rejected with 409 and never resurrect Blocked.
    let late = DestinationReceiptV1 {
        reservation_id: "res-1".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        child_session_id: "child-claude-1".into(),
        launch_generation: 1,
        handover_id: ho_id,
        handover_digest: ho_digest,
        destination_harness_id: "claude-code".into(),
        destination_configuration_digest: claude_cfg,
        channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
        received_at_unix_secs: deadline + 5,
    };
    let err = machine
        .confirm_destination_receipt(&late, deadline + 5)
        .unwrap_err();
    assert_eq!(err, FailoverError::LateReceiptRejected);
    assert_eq!(err.status_code(), 409);
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::FailoverReceiptTimeout
        }
    );

    // Observing termination of the blocked destination releases live-child capacity occupancy
    // without unblocking the attempt, lifting predecessor fencing, or accepting late receipts.
    assert_eq!(
        machine
            .record_blocked_destination_exit("child-claude-1", 2)
            .unwrap_err()
            .status_code(),
        409
    );
    machine
        .record_blocked_destination_exit("child-claude-1", 1)
        .unwrap();
    assert_eq!(machine.occupied_capacity_slots(), 0);
    assert!(!machine.unverified_destination_termination_required());
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::FailoverReceiptTimeout
        }
    );
    assert!(machine.session_at(0).unwrap().resume_forbidden);
    assert_eq!(
        machine.confirm_destination_receipt(&late, deadline + 6),
        Err(FailoverError::LateReceiptRejected)
    );
}

#[test]
fn oracle_09_mid_paste_delivery_failure_preserves_state_and_fences_predecessor() {
    let mut machine = new_machine(1, 2);
    let now = 1_766_820_800;
    let (ho_id, ho_digest) = advance_to_quiescing(&mut machine, now, "ho-midpaste");
    let grant = make_grant(
        &machine,
        "fg-midpaste",
        "claude-code",
        &hex64('e'),
        &ho_id,
        &ho_digest,
        4,
        now,
        now + 900,
        false,
    );
    machine
        .reserve_failover(&grant, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    machine
        .record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();
    machine.record_destination_delivery_failure().unwrap();

    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::DestinationDeliveryFailed
        }
    );
    assert!(machine.session_at(0).unwrap().resume_forbidden);
    // Spawned destination retains occupancy and requires termination until its actual exit is observed.
    assert!(!machine.session_at(1).unwrap().terminal_exit_observed);
    assert!(!machine.session_at(1).unwrap().capabilities_active);
    assert!(machine.unverified_destination_termination_required());
    assert_eq!(machine.occupied_capacity_slots(), 1);
    assert!(!machine.mixed_tool_failover());
    assert_eq!(
        machine.authorize_exact_resume("child-codex-0", &healthy_recheck_ctx(now + 10, 4)),
        Err(FailoverError::Conflict(
            "cannot exact-resume while failover slot is blocked"
        ))
    );
    machine
        .record_blocked_destination_exit("child-claude-1", 1)
        .unwrap();
    assert!(machine.session_at(1).unwrap().terminal_exit_observed);
    assert!(!machine.unverified_destination_termination_required());
    assert_eq!(machine.occupied_capacity_slots(), 0);
    assert_eq!(
        machine.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::DestinationDeliveryFailed
        }
    );
}

#[test]
fn oracle_10_crash_and_restart_recovery_with_durable_journal_and_tamper_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_766_820_900;

    // 10a: Crash in FailoverReserved (before spawn).
    let store_a = FailoverJournalStore::new(dir.path().join("res-a.json"));
    let mut ma = new_machine(1, 2);
    let (ho_a, dig_a) = advance_to_quiescing(&mut ma, now, "ho-crash-a");
    let ga = make_grant(
        &ma,
        "fg-crash-a",
        "claude-code",
        &hex64('e'),
        &ho_a,
        &dig_a,
        4,
        now,
        now + 900,
        false,
    );
    ma.reserve_failover(&ga, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    store_a.save(&ma).unwrap();

    let recovered_a = store_a.load_and_recover_after_restart(5).unwrap();
    assert_eq!(
        recovered_a.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::InterruptedFailoverRecovery
        }
    );
    assert!(recovered_a.session_at(0).unwrap().resume_forbidden);
    assert_eq!(recovered_a.occupied_capacity_slots(), 1);
    assert!(!recovered_a.mixed_tool_failover());

    // 10b: Crash in AwaitingDestinationReceipt (even with surviving spawned child -> NO auto-attach!).
    let store_b = FailoverJournalStore::new(dir.path().join("res-b.json"));
    let mut mb = new_machine(1, 2);
    let (ho_b, dig_b) = advance_to_quiescing(&mut mb, now, "ho-crash-b");
    let gb = make_grant(
        &mb,
        "fg-crash-b",
        "claude-code",
        &hex64('e'),
        &ho_b,
        &dig_b,
        4,
        now,
        now + 900,
        false,
    );
    mb.reserve_failover(&gb, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    mb.record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();
    store_b.save(&mb).unwrap();

    let mut recovered_b = store_b.load_and_recover_after_restart(5).unwrap();
    assert_eq!(
        recovered_b.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::InterruptedFailoverRecovery
        }
    );
    assert!(recovered_b.unverified_destination_termination_required());
    assert!(recovered_b.session_at(0).unwrap().resume_forbidden);
    assert!(!recovered_b.session_at(1).unwrap().capabilities_active);
    assert!(recovered_b.occupied_capacity_slots() >= 1);

    // Late receipt after restart recovery fails closed with 409.
    let late = DestinationReceiptV1 {
        reservation_id: "res-1".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        child_session_id: "child-claude-1".into(),
        launch_generation: 1,
        handover_id: ho_b,
        handover_digest: dig_b,
        destination_harness_id: "claude-code".into(),
        destination_configuration_digest: hex64('e'),
        channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
        received_at_unix_secs: now + 5,
    };
    assert_eq!(
        recovered_b.confirm_destination_receipt(&late, now + 5),
        Err(FailoverError::LateReceiptRejected)
    );

    // Recording exit of the retained destination after restart recovery releases occupancy
    // while keeping InterruptedFailoverRecovery blocked and late receipts rejected.
    recovered_b
        .record_blocked_destination_exit("child-claude-1", 1)
        .unwrap();
    assert_eq!(recovered_b.occupied_capacity_slots(), 0);
    assert!(!recovered_b.unverified_destination_termination_required());
    assert_eq!(
        recovered_b.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::InterruptedFailoverRecovery
        }
    );
    assert_eq!(
        recovered_b.confirm_destination_receipt(&late, now + 6),
        Err(FailoverError::LateReceiptRejected)
    );

    // 10c: Tampered journal and traversal workspace/reservation IDs fail closed.
    let raw = std::fs::read_to_string(store_b.path()).unwrap();
    let tampered = raw.replace("child-claude-1", "child-tampered");
    std::fs::write(store_b.path(), tampered).unwrap();
    assert!(matches!(
        store_b.load(),
        Err(FailoverJournalError::Corrupt(_))
    ));
    assert!(matches!(
        FailoverJournalStore::for_workspace_reservation(dir.path(), "../escape", "res-1"),
        Err(FailoverJournalError::Corrupt(_))
    ));
    assert!(matches!(
        FailoverJournalStore::for_workspace_reservation(dir.path(), "ws-1", ".."),
        Err(FailoverJournalError::Corrupt(_))
    ));
    let scoped =
        FailoverJournalStore::for_workspace_reservation(dir.path(), "ws-1", "res-ok").unwrap();
    scoped.save(&recovered_b).unwrap();
    assert_eq!(scoped.load().unwrap(), recovered_b);
}

#[test]
fn oracle_11_duplicate_events_across_restart_and_conflicting_payload_409() {
    let dir = tempfile::tempdir().unwrap();
    let store = FailoverJournalStore::new(dir.path().join("res-idem.json"));
    let now = 1_766_821_000;
    let claude_cfg = hex64('e');

    let mut machine = new_machine(1, 2);
    let cap = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    let cap_r1 = machine.observe_cap(&cap, true, false).unwrap().unwrap();
    store.save(&machine).unwrap();

    // Exact PauseOnCap replay after reload returns stored receipt; differing cap fails 409.
    let mut reloaded = store.load().unwrap();
    assert_eq!(
        reloaded.observe_cap(&cap, true, false).unwrap(),
        Some(cap_r1)
    );
    let diff_cap = direct_cap_input("child-codex-0", 1, now - 4, now, false);
    assert_eq!(
        reloaded
            .observe_cap(&diff_cap, true, false)
            .unwrap_err()
            .status_code(),
        409
    );

    // CommitFailoverHandover exact replay vs conflicting payload.
    let env = handover_envelope_bytes(&reloaded, "ho-idem", "Idempotent handover");
    let ho_r1 = reloaded
        .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
        .unwrap();
    store.save(&reloaded).unwrap();
    let mut reloaded = store.load().unwrap();
    assert_eq!(
        reloaded
            .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
            .unwrap(),
        ho_r1
    );
    let diff_env = handover_envelope_bytes(&reloaded, "ho-idem", "Modified handover");
    assert_eq!(
        reloaded
            .commit_failover_handover(HandoverAuthor::User, &diff_env, 1, 1)
            .unwrap_err()
            .status_code(),
        409
    );

    // ReserveFailover exact replay across restart vs conflicting continuationId or tampered body.
    reloaded
        .record_predecessor_exit_and_revoke("child-codex-0", 1)
        .unwrap();
    let ho_id = ho_r1.handover_id.clone().unwrap();
    let ho_digest = ho_r1.handover_digest.clone().unwrap();
    let grant = make_grant(
        &reloaded,
        "fg-idem",
        "claude-code",
        &claude_cfg,
        &ho_id,
        &ho_digest,
        4,
        now,
        now + 900,
        false,
    );
    let ctx = healthy_recheck_ctx(now + 1, 4);
    let mut drifted_ctx = ctx.clone();
    drifted_ctx.current_task_version = 2;
    assert_eq!(
        reloaded
            .reserve_failover(&grant, "cont-1", &drifted_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    let res_r1 = reloaded.reserve_failover(&grant, "cont-1", &ctx).unwrap();
    store.save(&reloaded).unwrap();
    let mut reloaded = store.load().unwrap();
    assert_eq!(
        reloaded.reserve_failover(&grant, "cont-1", &ctx).unwrap(),
        res_r1
    );
    assert_eq!(
        reloaded
            .reserve_failover(&grant, "cont-1-other", &ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    // Tampered replay preserving grant_id/grant_digest/continuation_id must also fail with 409!
    let mut tampered_replay = grant.clone();
    tampered_replay.destination_harness_id = "gemini".into();
    assert_eq!(
        reloaded
            .reserve_failover(&tampered_replay, "cont-1", &ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(reloaded.failover_count(), 1);

    // ConfirmDestinationReceipt exact replay across restart vs conflicting receipt.
    reloaded
        .record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();
    let dest_receipt = DestinationReceiptV1 {
        reservation_id: "res-1".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        child_session_id: "child-claude-1".into(),
        launch_generation: 1,
        handover_id: ho_id,
        handover_digest: ho_digest,
        destination_harness_id: "claude-code".into(),
        destination_configuration_digest: claude_cfg,
        channel_kind: DeliveryChannelKind::QualifiedAdapterReceipt,
        received_at_unix_secs: now + 5,
    };
    let conf_r1 = reloaded
        .confirm_destination_receipt(&dest_receipt, now + 5)
        .unwrap();
    store.save(&reloaded).unwrap();
    let mut reloaded = store.load().unwrap();
    assert_eq!(
        reloaded
            .confirm_destination_receipt(&dest_receipt, now + 6)
            .unwrap(),
        conf_r1
    );
    let mut conflict_receipt = dest_receipt;
    conflict_receipt.received_at_unix_secs = now + 9;
    assert_eq!(
        reloaded
            .confirm_destination_receipt(&conflict_receipt, now + 9)
            .unwrap_err()
            .status_code(),
        409
    );

    // Exact UserUi handover retry after confirm_destination_receipt advances current_index to 1
    // (and after journal reload) still looks up original source slot 0 and returns stored receipt.
    assert_eq!(reloaded.current_index(), 1);
    assert_eq!(
        reloaded
            .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
            .unwrap(),
        ho_r1
    );
    assert_eq!(
        reloaded
            .commit_failover_handover(HandoverAuthor::User, &diff_env, 1, 1)
            .unwrap_err()
            .status_code(),
        409
    );
}

#[test]
fn oracle_12_credential_permission_adapter_pty_paste_and_ownership_boundaries() {
    let now = 1_766_821_100;
    let claude_cfg = hex64('e');

    // 12a: Wider destination permissions rejected (400).
    let mut m1 = new_machine(1, 2);
    let (ho1, dig1) = advance_to_quiescing(&mut m1, now, "ho-perm");
    let g1 = make_grant(
        &m1,
        "fg-perm",
        "claude-code",
        &claude_cfg,
        &ho1,
        &dig1,
        4,
        now,
        now + 900,
        false,
    );
    let mut ctx = healthy_recheck_ctx(now + 1, 4);
    ctx.destination_permissions.insert("git_push".into());
    assert_eq!(
        m1.reserve_failover(&g1, "cont-1", &ctx)
            .unwrap_err()
            .status_code(),
        400
    );

    // 12b: Source credential forwarding rejected (400).
    let mut ctx_cred = healthy_recheck_ctx(now + 1, 4);
    ctx_cred
        .forwarded_source_credentials
        .push("OPENAI_API_KEY".into());
    assert_eq!(
        m1.reserve_failover(&g1, "cont-1", &ctx_cred)
            .unwrap_err()
            .status_code(),
        400
    );

    // 12c: Unqualified #740/#3533 adapter rejected (409).
    let mut ctx_unqual = healthy_recheck_ctx(now + 1, 4);
    ctx_unqual.destination_adapter_qualified_3533 = false;
    assert_eq!(
        m1.reserve_failover(&g1, "cont-1", &ctx_unqual),
        Err(FailoverError::AdapterNotQualified)
    );

    // 12d: Drifted worktree binding or competing live session rejected (409 -> OwnershipConflict).
    let mut ctx_drift = healthy_recheck_ctx(now + 1, 4);
    ctx_drift.source_worktree_binding_digest = hex64('9');
    let err_drift = m1.reserve_failover(&g1, "cont-1", &ctx_drift).unwrap_err();
    assert_eq!(err_drift.status_code(), 409);
    assert_eq!(
        m1.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::OwnershipConflict
        }
    );

    // 12e: Unverified PTY paste settle cannot certify DestinationReceiptV1 (#3533).
    let mut m2 = new_machine(1, 2);
    let (ho2, dig2) = advance_to_quiescing(&mut m2, now, "ho-paste");
    let g2 = make_grant(
        &m2,
        "fg-paste",
        "claude-code",
        &claude_cfg,
        &ho2,
        &dig2,
        4,
        now,
        now + 900,
        false,
    );
    m2.reserve_failover(&g2, "cont-1", &healthy_recheck_ctx(now + 1, 4))
        .unwrap();
    m2.record_destination_spawn_and_delivery("child-claude-1", 1, 4, now + 2, 30)
        .unwrap();
    let unverified = DestinationReceiptV1 {
        reservation_id: "res-1".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        child_session_id: "child-claude-1".into(),
        launch_generation: 1,
        handover_id: ho2,
        handover_digest: dig2,
        destination_harness_id: "claude-code".into(),
        destination_configuration_digest: claude_cfg,
        channel_kind: DeliveryChannelKind::PtyPasteUnverified,
        received_at_unix_secs: now + 4,
    };
    let err_paste = m2
        .confirm_destination_receipt(&unverified, now + 4)
        .unwrap_err();
    assert_eq!(err_paste.status_code(), 400);
    assert!(matches!(
        m2.state(),
        FailoverSlotState::AwaitingDestinationReceipt { .. }
    ));

    // 12f: Live predecessor (not yet exited/quiesced) rejected before reservation.
    let mut m3 = new_machine(1, 2);
    let cap = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    m3.observe_cap(&cap, true, false).unwrap().unwrap();
    let env = handover_envelope_bytes(&m3, "ho-live", "Still live");
    let ho3 = m3
        .commit_failover_handover(HandoverAuthor::User, &env, 1, 1)
        .unwrap();
    let g3 = make_grant(
        &m3,
        "fg-live",
        "claude-code",
        &hex64('e'),
        &ho3.handover_id.unwrap(),
        &ho3.handover_digest.unwrap(),
        4,
        now,
        now + 900,
        false,
    );
    assert_eq!(
        m3.reserve_failover(&g3, "cont-1", &healthy_recheck_ctx(now + 1, 4))
            .unwrap_err()
            .status_code(),
        409
    );

    // 12g: Live source child blocked on PlanRevokedOrCancelled can still record its terminal exit
    // to release occupied_capacity_slots() without unblocking the attempt or restoring authority.
    let mut m4 = new_machine(1, 2);
    let cap4 = direct_cap_input("child-codex-0", 1, now - 5, now, false);
    assert_eq!(
        m4.observe_cap(&cap4, false, true),
        Err(FailoverError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        m4.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::PlanRevokedOrCancelled
        }
    );
    assert_eq!(m4.occupied_capacity_slots(), 1);
    m4.record_predecessor_exit_and_revoke("child-codex-0", 1)
        .unwrap();
    assert_eq!(m4.occupied_capacity_slots(), 0);
    assert!(!m4.active_session().capabilities_active);
    assert_eq!(
        m4.state(),
        &FailoverSlotState::Blocked {
            reason: FailoverBlockReason::PlanRevokedOrCancelled
        }
    );
}
