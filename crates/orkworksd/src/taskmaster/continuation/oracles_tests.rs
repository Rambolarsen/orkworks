use super::handover::{
    start_ordinary_fresh_continuation, AdvisoryContextEvidence, CheckpointReason,
    ContinuationHandoverV1, ContinuationMode, ContinuationPolicy, HandoverAuthor, HandoverSlots,
    HandoverSourceBinding, HandoverSourceKind, HandoverSubmission, OrchestratedSourceRef,
};
use super::state_machine::{
    BlockReason, ContinuationCaller, ContinuationMachine, ContinuationSlotState,
    LogicalAttemptIdentity, ReserveTrigger, RunContext, VerifiedChildAttachment,
};
use super::{
    ContinuationError, HANDOVER_DIGEST_DOMAIN, HANDOVER_SCHEMA_VERSION, HARD_MAX_CONTINUATIONS,
    MAX_ARTIFACT_REFERENCES, MAX_HANDOVER_CANONICAL_BYTES, MAX_HANDOVER_ENVELOPE_BYTES,
};
use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};

const CONFIG_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REPO_DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const WORKTREE_DIGEST: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const ALT_WORKTREE_DIGEST: &str =
    "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const HEAD_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn sample_identity() -> LogicalAttemptIdentity {
    LogicalAttemptIdentity {
        workspace_id: "ws-orkworks".into(),
        run_id: "run-001".into(),
        plan_id: "plan-001".into(),
        plan_revision: 3,
        task_id: "task-impl".into(),
        reservation_id: "res-task-impl-01".into(),
        assignment_task_version: 7,
        configuration_digest: CONFIG_DIGEST.into(),
        repository_binding_digest: REPO_DIGEST.into(),
        source_worktree_binding_digest: WORKTREE_DIGEST.into(),
    }
}

fn sample_ctx() -> RunContext {
    RunContext {
        workspace_id: "ws-orkworks".into(),
        repository_binding_digest: REPO_DIGEST.into(),
        source_worktree_binding_digest: WORKTREE_DIGEST.into(),
        plan_grant_active: true,
        run_cancelled: false,
        task_failed_or_blocked: false,
        current_task_version: 7,
        live_child_ceiling: 4,
        other_live_children_and_reservations: 1,
        adapter_qualified_for_auto: true,
        sidecar_generation: 1,
    }
}

fn orchestrated_envelope(
    handover_id: &str,
    predecessor_session_id: &str,
    predecessor_index: u8,
    predecessor_launch_gen: u64,
    next_action: &str,
) -> Vec<u8> {
    let sub = HandoverSubmission {
        schema_version: HANDOVER_SCHEMA_VERSION,
        handover_id: handover_id.into(),
        source_kind: HandoverSourceKind::OrchestratedChild,
        source_binding: HandoverSourceBinding {
            workspace_id: "ws-orkworks".into(),
            predecessor_session_id: predecessor_session_id.into(),
            predecessor_continuation_index: predecessor_index,
            predecessor_launch_generation: predecessor_launch_gen,
            orchestrated: Some(OrchestratedSourceRef {
                run_id: "run-001".into(),
                plan_id: "plan-001".into(),
                plan_revision: 3,
                task_id: "task-impl".into(),
                reservation_id: "res-task-impl-01".into(),
                configuration_digest: CONFIG_DIGEST.into(),
            }),
            repository_binding_digest: REPO_DIGEST.into(),
            source_worktree_binding_digest: WORKTREE_DIGEST.into(),
            branch: "feature/bounded-continuation".into(),
            head_commit: HEAD_COMMIT.into(),
        },
        checkpoint_reason: CheckpointReason::NaturalCheckpoint,
        advisory_context_evidence: Some(AdvisoryContextEvidence {
            context_fill_percent: Some(68),
            turn_count: Some(24),
            compaction_count: Some(1),
        }),
        slots: HandoverSlots {
            objective_and_criteria: "Implement continuation slot state machine".into(),
            completed_verified: vec!["Defined ContinuationHandoverV1 schema".into()],
            decisions: vec!["Preserve single reservationId across rotations".into()],
            tried_and_failed: vec!["Avoided mutable reservation splitting".into()],
            verification_evidence: vec!["cargo test continuation".into()],
            blockers_remaining: vec![],
            next_safe_action: next_action.into(),
            artifact_references: vec![
                "crates/orkworksd/src/taskmaster/continuation/mod.rs".into(),
                "PR#3531".into(),
            ],
        },
    };
    serde_json::to_vec(&sub).expect("serialize submission")
}

fn ordinary_envelope(handover_id: &str, predecessor_session_id: &str) -> Vec<u8> {
    let sub = HandoverSubmission {
        schema_version: HANDOVER_SCHEMA_VERSION,
        handover_id: handover_id.into(),
        source_kind: HandoverSourceKind::OrdinarySession,
        source_binding: HandoverSourceBinding {
            workspace_id: "ws-orkworks".into(),
            predecessor_session_id: predecessor_session_id.into(),
            predecessor_continuation_index: 0,
            predecessor_launch_generation: 1,
            orchestrated: None,
            repository_binding_digest: REPO_DIGEST.into(),
            source_worktree_binding_digest: WORKTREE_DIGEST.into(),
            branch: "feat/manual-work".into(),
            head_commit: "unknown".into(),
        },
        checkpoint_reason: CheckpointReason::UserRequested,
        advisory_context_evidence: None,
        slots: HandoverSlots {
            objective_and_criteria: "Continue manual refactoring in a fresh conversation".into(),
            completed_verified: vec!["Audited current tests".into()],
            decisions: vec![],
            tried_and_failed: vec![],
            verification_evidence: vec![],
            blockers_remaining: vec![],
            next_safe_action: "Refactor parser helper".into(),
            artifact_references: vec!["docs/adr/0146-bounded-fresh-session-continuation.md".into()],
        },
    };
    serde_json::to_vec(&sub).expect("serialize ordinary submission")
}

// ---------------------------------------------------------------------------
// Handover validation, bounds, digesting, and policy contract tests
// ---------------------------------------------------------------------------

#[test]
fn handover_digest_matches_domain_separated_canonical_json_and_bounds() {
    let env = orchestrated_envelope("ho-001", "child-0", 0, 1, "Launch successor");
    let sealed =
        ContinuationHandoverV1::seal_from_envelope(&env, HandoverAuthor::Child).expect("seal");
    sealed.verify().expect("verify sealed handover");
    assert_eq!(sealed.author, HandoverAuthor::Child);

    // Independently recompute sha256("orkworks.continuation-handover.v1\n" || canonical_without_digest).
    let mut val = serde_json::to_value(&sealed).expect("to_value");
    val.as_object_mut().unwrap().remove("contentDigest");
    let mut preimage = format!("{HANDOVER_DIGEST_DOMAIN}\n").into_bytes();
    preimage.extend(canonical_json_bytes(&val).expect("canonical"));
    assert_eq!(sealed.content_digest, sha256_hex(&preimage));

    // Tampering with any field invalidates verify().
    let mut tampered = sealed.clone();
    tampered.slots.next_safe_action = "Escalate privileges".into();
    assert_eq!(
        tampered.verify(),
        Err(ContinuationError::Invalid("contentDigest mismatch"))
    );

    // Caller cannot supply or forge `author` or `contentDigest` inside the envelope.
    let mut raw: serde_json::Value = serde_json::from_slice(&env).unwrap();
    raw["author"] = serde_json::json!({"kind": "user"});
    let forged = serde_json::to_vec(&raw).unwrap();
    assert_eq!(
        ContinuationHandoverV1::seal_from_envelope(&forged, HandoverAuthor::Child),
        Err(ContinuationError::Invalid(
            "malformed handover submission envelope"
        ))
    );

    // 16 KiB submission envelope cap fails closed with 413.
    let oversized_env = vec![b' '; MAX_HANDOVER_ENVELOPE_BYTES + 1];
    let err = ContinuationHandoverV1::seal_from_envelope(&oversized_env, HandoverAuthor::Child)
        .unwrap_err();
    assert_eq!(err.status_code(), 413);

    // 8 KiB canonical JSON cap fails closed with 413 even when envelope <= 16 KiB.
    let mut big_sub: HandoverSubmission = serde_json::from_slice(&env).unwrap();
    big_sub.slots.completed_verified = vec!["a".repeat(3000), "b".repeat(3000), "c".repeat(3000)];
    let big_env = serde_json::to_vec(&big_sub).unwrap();
    assert!(big_env.len() <= MAX_HANDOVER_ENVELOPE_BYTES);
    assert!(big_env.len() > MAX_HANDOVER_CANONICAL_BYTES);
    let err =
        ContinuationHandoverV1::seal_from_envelope(&big_env, HandoverAuthor::Child).unwrap_err();
    assert_eq!(err.status_code(), 413);

    // Max 32 artifact references: 32 succeeds, 33 fails, traversal fails.
    let mut refs_sub: HandoverSubmission = serde_json::from_slice(&env).unwrap();
    refs_sub.slots.artifact_references = (0..MAX_ARTIFACT_REFERENCES)
        .map(|i| format!("docs/ref-{i}.md"))
        .collect();
    assert!(
        ContinuationHandoverV1::seal_submission(refs_sub.clone(), HandoverAuthor::Child).is_ok()
    );
    refs_sub
        .slots
        .artifact_references
        .push("docs/ref-32.md".into());
    assert!(ContinuationHandoverV1::seal_submission(refs_sub, HandoverAuthor::Child).is_err());

    let mut trav_sub: HandoverSubmission = serde_json::from_slice(&env).unwrap();
    trav_sub.slots.artifact_references = vec!["../secrets.env".into()];
    assert!(ContinuationHandoverV1::seal_submission(trav_sub, HandoverAuthor::Child).is_err());
}

#[test]
fn continuation_policy_defaults_and_hard_cap_of_four() {
    let default = ContinuationPolicy::default();
    assert!(!default.enabled);
    assert_eq!(default.mode, ContinuationMode::ManualOnly);
    assert_eq!(default.max_continuations, 0);
    assert_eq!(default.effective_max_continuations(Some(4), Some(4)), 0);

    let over_cap = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::AutoOnTerminalCheckpoint,
        max_continuations: HARD_MAX_CONTINUATIONS + 1,
    };
    assert!(over_cap.validate().is_err());

    let enabled = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::AutoOnTerminalCheckpoint,
        max_continuations: 4,
    };
    assert!(enabled.validate().is_ok());
    assert_eq!(enabled.effective_max_continuations(Some(3), Some(2)), 2);
}

// ---------------------------------------------------------------------------
// 11 Model-Free Verification Oracles (ADR 0146 / Design Spec)
// ---------------------------------------------------------------------------

#[test]
fn oracle_01_positive_manual_orchestrated_continuation() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();

    let env = orchestrated_envelope("ho-1", "child-0", 0, 1, "Continue tests in fresh slot");
    let commit_receipt = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);
    assert!(!machine.dependency_advanced());

    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);
    assert!(!machine.session_at(0).unwrap().capabilities_active);

    // Auto trigger must be rejected in manual_only mode.
    assert!(machine
        .reserve_successor(1, ReserveTrigger::AutoOnTerminalCheckpoint, "cont-1", &ctx)
        .is_err());

    // User acknowledges quiescence -> successor reserved, predecessor permanently fenced.
    let reserve_receipt = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorReserved);
    assert_eq!(reserve_receipt.continuation_index, 1);
    assert_eq!(
        reserve_receipt.handover_digest,
        commit_receipt.handover_digest
    );
    assert!(machine.session_at(0).unwrap().resume_forbidden);

    let committed_bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();
    let successor = machine
        .attach_successor_child("child-1", Some("native-1".into()), &committed_bytes, &ctx)
        .unwrap()
        .clone();
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorActive);
    assert_eq!(successor.continuation_index, 1);
    assert_eq!(successor.child_session_id, "child-1");
    assert_eq!(machine.identity().reservation_id, "res-task-impl-01");
    assert_eq!(machine.identity().assignment_task_version, 7);
    assert!(!machine.dependency_advanced());
}

#[test]
fn oracle_02_positive_opt_in_auto_continuation() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::AutoOnTerminalCheckpoint,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut ctx = sample_ctx();

    let env = orchestrated_envelope("ho-auto-1", "child-0", 0, 1, "Continue automatically");
    let commit = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert!(!machine.session_at(0).unwrap().capabilities_active);

    // Unqualified adapter cannot auto-rotate.
    ctx.adapter_qualified_for_auto = false;
    assert_eq!(
        machine.reserve_successor(1, ReserveTrigger::AutoOnTerminalCheckpoint, "cont-1", &ctx),
        Err(ContinuationError::AdapterNotQualifiedForAuto)
    );

    // Qualified adapter auto-reserves and launches with pinned handoverDigest; no dependency advanced.
    ctx.adapter_qualified_for_auto = true;
    let reserved = machine
        .reserve_successor(1, ReserveTrigger::AutoOnTerminalCheckpoint, "cont-1", &ctx)
        .unwrap();
    assert_eq!(reserved.handover_digest, commit.handover_digest);
    let committed_bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child(
            "child-1",
            Some("native-auto-1".into()),
            &committed_bytes,
            &ctx,
        )
        .unwrap();
    assert_eq!(machine.current_index(), 1);
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorActive);
    assert!(!machine.dependency_advanced());
}

#[test]
fn oracle_03_positive_ordinary_fresh_continuation() {
    let env = ordinary_envelope("ho-ord-1", "ord-session-0");
    let started = start_ordinary_fresh_continuation("ord-session-1", "lin-001", &env).unwrap();
    assert_eq!(started.new_session_id, "ord-session-1");
    assert_eq!(started.handover.author, HandoverAuthor::User);
    assert_eq!(
        started.handover.source_kind,
        HandoverSourceKind::OrdinarySession
    );
    assert!(started.handover.source_binding.orchestrated.is_none());
    assert_eq!(started.lineage.lineage_id, "lin-001");
    assert_eq!(started.lineage.predecessor_session_id, "ord-session-0");
    assert_eq!(started.lineage.continuation_index, 1);
    assert_eq!(
        started.lineage.handover_digest,
        started.handover.content_digest
    );
    assert!(started.lineage.logical_reservation_id.is_none());
}

#[test]
fn oracle_04_negative_stale_checkpoint() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env = orchestrated_envelope("ho-stale", "child-0", 0, 1, "Next");

    // Outdated expectedTaskVersion -> 409 Conflict.
    let err = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 6,
            },
            &env,
            &ctx,
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(machine.state(), ContinuationSlotState::Active);
    assert!(machine.committed_handovers().is_empty());

    // Exact resume bumps launchGeneration to 2; old launchGeneration 1 -> 401 Unauthorized.
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine.authorize_exact_resume("child-0", &ctx).unwrap();
    let err = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 401);
    assert_eq!(machine.state(), ContinuationSlotState::Active);
    assert!(machine.committed_handovers().is_empty());
    assert!(machine.pending_reservation().is_none());
}

#[test]
fn oracle_05_negative_duplicate_continuation_request() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let caller = ContinuationCaller::Child {
        child_session_id: "child-0".into(),
        launch_generation: 1,
        expected_task_version: 7,
    };

    let env_a = orchestrated_envelope("ho-dup", "child-0", 0, 1, "Plan A");
    let first = machine.request_continuation(&caller, &env_a, &ctx).unwrap();
    // Exact retry returns stored receipt (200) without duplicating handover.
    let retry = machine.request_continuation(&caller, &env_a, &ctx).unwrap();
    assert_eq!(retry, first);
    assert_eq!(machine.committed_handovers().len(), 1);

    // Differing payload for same continuationIndex fails closed (409).
    let env_b = orchestrated_envelope("ho-dup", "child-0", 0, 1, "Plan B");
    let err = machine
        .request_continuation(&caller, &env_b, &ctx)
        .unwrap_err();
    assert_eq!(err.status_code(), 409);

    // Same idempotency guarantees for reserve_successor (before and after attachment).
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    let res_first = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    let res_retry = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(res_retry, res_first);

    let res_conflict = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1-other", &ctx)
        .unwrap_err();
    assert_eq!(res_conflict.status_code(), 409);

    // Exact retry for slot 1 AFTER attachment advances current_index to 1 still returns stored receipt.
    let bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child("child-1", None, &bytes, &ctx)
        .unwrap();
    assert_eq!(machine.current_index(), 1);
    let res_retry_after_attach = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(res_retry_after_attach, res_first);
}

#[test]
fn oracle_06_negative_missing_or_conflicting_ownership() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let caller = ContinuationCaller::Child {
        child_session_id: "child-0".into(),
        launch_generation: 1,
        expected_task_version: 7,
    };
    let env = orchestrated_envelope("ho-own", "child-0", 0, 1, "Next");

    // Foreign workspace rejected.
    let mut foreign_ws = sample_ctx();
    foreign_ws.workspace_id = "ws-foreign".into();
    assert_eq!(
        machine
            .request_continuation(&caller, &env, &foreign_ws)
            .unwrap_err()
            .status_code(),
        409
    );

    // Worktree binding digest mismatch rejected.
    let mut wrong_wt = sample_ctx();
    wrong_wt.source_worktree_binding_digest = ALT_WORKTREE_DIGEST.into();
    assert_eq!(
        machine
            .request_continuation(&caller, &env, &wrong_wt)
            .unwrap_err()
            .status_code(),
        409
    );

    // Predecessor still live when reservation is attempted -> fails closed.
    let ctx = sample_ctx();
    machine.request_continuation(&caller, &env, &ctx).unwrap();
    let err = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert!(machine.pending_reservation().is_none());
}

#[test]
fn oracle_07_negative_capacity_or_continuation_cap_exhaustion() {
    // Part A: continuationIndex == maxContinuations -> rejected, counter never wraps.
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 1,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env0 = orchestrated_envelope("ho-cap-0", "child-0", 0, 1, "Rotate to 1");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env0,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    let bytes0 = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child("child-1", None, &bytes0, &ctx)
        .unwrap();
    assert_eq!(machine.current_index(), 1);

    let env1 = orchestrated_envelope("ho-cap-1", "child-1", 1, 1, "Attempt rotate to 2");
    assert_eq!(
        machine.request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-1".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env1,
            &ctx,
        ),
        Err(ContinuationError::ContinuationCapExhausted)
    );
    assert_eq!(machine.current_index(), 1);

    // Part B: live-child ceiling reached by other live children / unattached reservations.
    let policy2 = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut m2 = ContinuationMachine::new(
        sample_identity(),
        policy2,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut full_ctx = sample_ctx();
    full_ctx.live_child_ceiling = 2;
    full_ctx.other_live_children_and_reservations = 2;
    m2.request_continuation(
        &ContinuationCaller::Child {
            child_session_id: "child-0".into(),
            launch_generation: 1,
            expected_task_version: 7,
        },
        &env0,
        &full_ctx,
    )
    .unwrap();
    m2.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(
        m2.reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &full_ctx),
        Err(ContinuationError::CapacityExhausted)
    );
    assert_eq!(
        m2.state(),
        ContinuationSlotState::Blocked(BlockReason::CapacityExhausted)
    );
    assert!(m2.pending_reservation().is_none());
}

#[test]
fn oracle_08_negative_plan_revocation_or_cancellation() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::AutoOnTerminalCheckpoint,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut ctx = sample_ctx();
    let env = orchestrated_envelope("ho-revoked", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();

    // Plan grant revoked before successor_reserved -> denied, transitions to Blocked,
    // committed handover retained as history only.
    ctx.plan_grant_active = false;
    assert_eq!(
        machine.reserve_successor(1, ReserveTrigger::AutoOnTerminalCheckpoint, "cont-1", &ctx),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        machine.state(),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );
    assert!(machine.pending_reservation().is_none());
    assert_eq!(machine.committed_handovers().len(), 1);

    // Run cancellation after handover commit also transitions to Blocked and retains history.
    let mut m_cancel = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut cancel_ctx = sample_ctx();
    m_cancel
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &cancel_ctx,
        )
        .unwrap();
    m_cancel.observe_predecessor_exit("child-0", 1).unwrap();
    cancel_ctx.run_cancelled = true;
    assert_eq!(
        m_cancel.reserve_successor(
            1,
            ReserveTrigger::AutoOnTerminalCheckpoint,
            "cont-1",
            &cancel_ctx
        ),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        m_cancel.state(),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );
    assert_eq!(m_cancel.committed_handovers().len(), 1);
}

#[test]
fn oracle_09_negative_crash_recovery_after_reservation() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env = orchestrated_envelope("ho-crash", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorReserved);
    assert_eq!(machine.occupied_capacity_slots(), 1);

    // Sidecar restarts with no verified child attachment -> Blocked, reservation slot retained
    // consuming capacity, never auto-spawns a second child.
    let mut restart_ctx = ctx.clone();
    restart_ctx.sidecar_generation = 2;
    let recovered = machine.recover_after_restart(&restart_ctx, None);
    assert_eq!(
        recovered,
        ContinuationSlotState::Blocked(BlockReason::InterruptedLaunchRecovery)
    );
    assert_eq!(machine.occupied_capacity_slots(), 1);
    assert_eq!(machine.current_index(), 0);

    // Contrast: exact durable proof attaches cleanly on restart.
    let mut m2 = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    m2.request_continuation(
        &ContinuationCaller::Child {
            child_session_id: "child-0".into(),
            launch_generation: 1,
            expected_task_version: 7,
        },
        &env,
        &ctx,
    )
    .unwrap();
    m2.observe_predecessor_exit("child-0", 1).unwrap();
    m2.reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    let proof = VerifiedChildAttachment {
        reservation_id: "res-task-impl-01".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        configuration_digest: CONFIG_DIGEST.into(),
        child_session_id: "child-1".into(),
        native_session_id: Some("native-1".into()),
        launch_generation: 1,
    };
    assert_eq!(
        m2.recover_after_restart(&restart_ctx, Some(&proof)),
        ContinuationSlotState::SuccessorActive
    );
    assert_eq!(m2.current_index(), 1);
}

#[test]
fn oracle_10_negative_stale_predecessor_report() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();

    // Predecessor registers a pending #744 candidate and submits a valid #742 report before rotation.
    machine
        .register_pending_candidate("cand-pred-0", "child-0", 1)
        .unwrap();
    machine
        .submit_research_report("child-0", 1, "rep-0")
        .unwrap();

    let env = orchestrated_envelope("ho-rep", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();

    // Pending predecessor candidate is superseded on rotation.
    assert!(machine.is_candidate_superseded("cand-pred-0"));

    // Attach successor and let successor record its own report.
    let bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child("child-1", None, &bytes, &ctx)
        .unwrap();
    machine
        .submit_research_report("child-1", 1, "rep-1")
        .unwrap();

    // Fenced predecessor attempts a late #742 report and #744 candidate -> rejected (401),
    // successor state and report head remain untouched.
    assert_eq!(
        machine
            .submit_research_report("child-0", 1, "rep-stale")
            .unwrap_err()
            .status_code(),
        401
    );
    assert_eq!(
        machine
            .register_pending_candidate("cand-stale", "child-0", 1)
            .unwrap_err()
            .status_code(),
        401
    );
    assert_eq!(machine.accepted_reports().len(), 2);
    assert_eq!(machine.accepted_reports()[1].3, "rep-1");
}

#[test]
fn oracle_11_negative_forbidden_predecessor_resume() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env = orchestrated_envelope("ho-fence", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();

    // Immediately after successor_reserved, predecessor resume is permanently forbidden.
    assert_eq!(
        machine.authorize_exact_resume("child-0", &ctx),
        Err(ContinuationError::PredecessorResumeForbidden)
    );

    // Attach successor and then end successor -> predecessor resume STILL permanently forbidden.
    let bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child("child-1", None, &bytes, &ctx)
        .unwrap();
    machine.observe_predecessor_exit("child-1", 1).unwrap();
    assert_eq!(
        machine.authorize_exact_resume("child-0", &ctx),
        Err(ContinuationError::PredecessorResumeForbidden)
    );
    assert!(!machine.session_at(0).unwrap().capabilities_active);

    // Meanwhile exact resume of the unfenced successor (continuationIndex = 1) still works
    // and mints launchGeneration = 2 on the same continuationIndex and childSessionId.
    let resumed = machine.authorize_exact_resume("child-1", &ctx).unwrap();
    assert_eq!(resumed.continuation_index, 1);
    assert_eq!(resumed.child_session_id, "child-1");
    assert_eq!(resumed.launch_generation, 2);
}

#[test]
fn manual_continuation_cancel_before_exit_allows_fresh_request() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let caller = ContinuationCaller::UserUi {
        expected_task_version: 7,
    };
    let env1 = orchestrated_envelope("ho-cancel-1", "child-0", 0, 1, "First attempt");
    machine.request_continuation(&caller, &env1, &ctx).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);

    machine.cancel_pending_manual_continuation().unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Active);

    let env2 = orchestrated_envelope("ho-cancel-2", "child-0", 0, 1, "Second attempt");
    let receipt = machine.request_continuation(&caller, &env2, &ctx).unwrap();
    assert_eq!(receipt.handover_id, "ho-cancel-2");
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);
}

#[test]
fn multi_hop_rotation_reaches_hard_cap_four_and_fences_all_predecessors() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::AutoOnTerminalCheckpoint,
        max_continuations: HARD_MAX_CONTINUATIONS,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();

    for idx in 0..HARD_MAX_CONTINUATIONS {
        let cur_child = format!("child-{idx}");
        let next_idx = idx + 1;
        let env = orchestrated_envelope(
            &format!("ho-hop-{next_idx}"),
            &cur_child,
            idx,
            1,
            &format!("Continue slot {next_idx}"),
        );
        machine
            .request_continuation(
                &ContinuationCaller::Child {
                    child_session_id: cur_child.clone(),
                    launch_generation: 1,
                    expected_task_version: 7,
                },
                &env,
                &ctx,
            )
            .unwrap();
        machine.observe_predecessor_exit(&cur_child, 1).unwrap();
        machine
            .reserve_successor(
                next_idx,
                ReserveTrigger::AutoOnTerminalCheckpoint,
                &format!("cont-{next_idx}"),
                &ctx,
            )
            .unwrap();
        let bytes = machine
            .committed_handovers()
            .last()
            .unwrap()
            .canonical_bytes()
            .unwrap();
        machine
            .attach_successor_child(&format!("child-{next_idx}"), None, &bytes, &ctx)
            .unwrap();
    }

    assert_eq!(machine.current_index(), HARD_MAX_CONTINUATIONS);
    for pred in 0..HARD_MAX_CONTINUATIONS {
        assert_eq!(
            machine.authorize_exact_resume(&format!("child-{pred}"), &ctx),
            Err(ContinuationError::PredecessorResumeForbidden)
        );
    }
    let env_over = orchestrated_envelope("ho-hop-5", "child-4", 4, 1, "Too many hops");
    assert_eq!(
        machine.request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-4".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env_over,
            &ctx,
        ),
        Err(ContinuationError::ContinuationCapExhausted)
    );
    assert_eq!(machine.current_index(), HARD_MAX_CONTINUATIONS);
}

#[test]
fn stale_sidecar_generation_rejected_before_checkpoint_commit() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut ctx = sample_ctx();
    ctx.sidecar_generation = 2;
    let env = orchestrated_envelope("ho-gen", "child-0", 0, 1, "Next");
    let err = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap_err();
    assert_eq!(err.status_code(), 401);
    assert_eq!(machine.state(), ContinuationSlotState::Active);
    assert!(machine.committed_handovers().is_empty());
}

#[test]
fn exact_resume_from_quiescing_invalidates_pending_handover_and_restores_active() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env_old = orchestrated_envelope("ho-old", "child-0", 0, 1, "Old gen");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env_old,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);

    // Exact resume before successor_reserved invalidates pending handover & restores Active.
    let resumed = machine.authorize_exact_resume("child-0", &ctx).unwrap();
    assert_eq!(resumed.launch_generation, 2);
    assert_eq!(machine.state(), ContinuationSlotState::Active);

    // Resumed child can now submit a fresh checkpoint for launchGeneration 2.
    let env_new = orchestrated_envelope("ho-new", "child-0", 0, 2, "New gen");
    let receipt = machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 2,
                expected_task_version: 7,
            },
            &env_new,
            &ctx,
        )
        .unwrap();
    assert_eq!(receipt.handover_id, "ho-new");
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);
}

#[test]
fn attach_successor_child_blocks_if_plan_revoked_after_reservation() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut ctx = sample_ctx();
    let env = orchestrated_envelope("ho-late-revoke", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    let bytes = machine.committed_handovers()[0].canonical_bytes().unwrap();

    // Plan grant revoked between reserve_successor and attach_successor_child.
    ctx.plan_grant_active = false;
    assert_eq!(
        machine.attach_successor_child("child-1", None, &bytes, &ctx),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        machine.state(),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );
    assert_eq!(machine.current_index(), 0);
    assert_eq!(machine.occupied_capacity_slots(), 1);
}

#[test]
fn authorize_exact_resume_rejected_when_blocked_by_plan_revocation_or_capacity() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let mut ctx = sample_ctx();
    let env = orchestrated_envelope("ho-block-resume", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();

    // Plan revoked before reserve_successor -> Blocked(PlanRevokedOrCancelled) with resume_forbidden still false.
    ctx.plan_grant_active = false;
    assert_eq!(
        machine.reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(
        machine.state(),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );

    // Exact resume MUST be rejected without mutating launch_generation or restoring capabilities.
    assert_eq!(
        machine.authorize_exact_resume("child-0", &ctx),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(machine.active_session().launch_generation, 1);
    assert!(!machine.active_session().capabilities_active);
    assert!(matches!(
        machine.submit_research_report("child-0", 1, "late-blocked-report"),
        Err(ContinuationError::Unauthorized(_))
    ));
}

#[test]
fn user_ui_continuation_after_terminal_exit_transitions_directly_to_quiescing() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();

    // Child exits normally before user decides to continue via UI.
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Active);

    // User initiates continuation via UI after exit -> transitions directly to Quiescing.
    let env = orchestrated_envelope("ho-ui-after-exit", "child-0", 0, 1, "Continue after exit");
    let receipt = machine
        .request_continuation(
            &ContinuationCaller::UserUi {
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    assert_eq!(receipt.handover_id, "ho-ui-after-exit");
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);

    // Reservation succeeds immediately on user quiescence acknowledgement without duplicate exit.
    let res_receipt = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(res_receipt.continuation_index, 1);
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorReserved);
}

#[test]
fn exact_resume_supersedes_pending_result_candidates() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();

    let ctx = sample_ctx();
    machine
        .register_pending_candidate("cand-gen-1", "child-0", 1)
        .unwrap();
    assert!(!machine.is_candidate_superseded("cand-gen-1"));

    machine.observe_predecessor_exit("child-0", 1).unwrap();
    let resumed = machine.authorize_exact_resume("child-0", &ctx).unwrap();
    assert_eq!(resumed.launch_generation, 2);

    // Exact resume supersedes prior-generation pending candidates (#744).
    assert!(machine.is_candidate_superseded("cand-gen-1"));
    assert_eq!(
        machine
            .register_pending_candidate("cand-stale-gen-1", "child-0", 1)
            .unwrap_err()
            .status_code(),
        401
    );

    // Resumed generation can register a fresh candidate that remains active until superseded.
    machine
        .register_pending_candidate("cand-gen-2", "child-0", 2)
        .unwrap();
    assert!(!machine.is_candidate_superseded("cand-gen-2"));
}

#[test]
fn stale_exit_observation_from_prior_launch_generation_is_rejected() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();

    // Launch generation 1 exits and is exactly resumed as launch generation 2 (same childSessionId).
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    let resumed = machine.authorize_exact_resume("child-0", &ctx).unwrap();
    assert_eq!(resumed.launch_generation, 2);
    assert!(resumed.capabilities_active);

    // Resumed child commits a new checkpoint for launch generation 2.
    let env = orchestrated_envelope("ho-gen-2", "child-0", 0, 2, "Continue from gen 2");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 2,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);

    // Delayed or repeated exit observation for launch generation 1 MUST be rejected without
    // revoking launch generation 2 capabilities or transitioning to Quiescing.
    let err = machine.observe_predecessor_exit("child-0", 1).unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(machine.state(), ContinuationSlotState::HandoverCommitted);
    assert!(machine.active_session().capabilities_active);
    assert!(!machine.active_session().terminal_exit_observed);
    assert_eq!(
        machine
            .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
            .unwrap_err()
            .status_code(),
        409
    );

    // Observing exit for active launch generation 2 revokes capabilities and enters Quiescing.
    machine.observe_predecessor_exit("child-0", 2).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);
    assert!(!machine.active_session().capabilities_active);
    assert!(machine.active_session().terminal_exit_observed);
}

#[test]
fn reserve_successor_ownership_mismatch_leaves_quiescing_retryable_without_fencing() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let env = orchestrated_envelope("ho-own-res", "child-0", 0, 1, "Next");
    machine
        .request_continuation(
            &ContinuationCaller::Child {
                child_session_id: "child-0".into(),
                launch_generation: 1,
                expected_task_version: 7,
            },
            &env,
            &ctx,
        )
        .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);

    // Mismatched ownership context at reserve_successor fails closed with retryable 409
    // before predecessor fencing, keeping Quiescing intact.
    let mut wrong_ctx = sample_ctx();
    wrong_ctx.source_worktree_binding_digest = ALT_WORKTREE_DIGEST.into();
    let err = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &wrong_ctx)
        .unwrap_err();
    assert_eq!(err.status_code(), 409);
    assert_eq!(machine.state(), ContinuationSlotState::Quiescing);
    assert!(!machine.session_at(0).unwrap().resume_forbidden);
    assert!(machine.pending_reservation().is_none());

    // Subsequent call with matching ownership succeeds cleanly.
    let receipt = machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    assert_eq!(receipt.continuation_index, 1);
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorReserved);
    assert!(machine.session_at(0).unwrap().resume_forbidden);
}

#[test]
fn recover_after_restart_blocks_and_retains_reservation_when_authority_revoked() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let proof = VerifiedChildAttachment {
        reservation_id: "res-task-impl-01".into(),
        continuation_index: 1,
        continuation_id: "cont-1".into(),
        configuration_digest: CONFIG_DIGEST.into(),
        child_session_id: "child-1".into(),
        native_session_id: Some("native-1".into()),
        launch_generation: 1,
    };
    let setup_reserved = || {
        let mut machine = ContinuationMachine::new(
            sample_identity(),
            policy,
            None,
            None,
            "cont-0".into(),
            "child-0".into(),
            1,
        )
        .unwrap();
        let ctx = sample_ctx();
        let env = orchestrated_envelope("ho-rec-auth", "child-0", 0, 1, "Next");
        machine
            .request_continuation(
                &ContinuationCaller::Child {
                    child_session_id: "child-0".into(),
                    launch_generation: 1,
                    expected_task_version: 7,
                },
                &env,
                &ctx,
            )
            .unwrap();
        machine.observe_predecessor_exit("child-0", 1).unwrap();
        machine
            .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
            .unwrap();
        machine
    };

    // Case 1: Plan grant revoked before restart recovery -> Blocked(PlanRevokedOrCancelled),
    // reservation retained consuming capacity, proof does NOT restore capabilities.
    let mut m_revoked = setup_reserved();
    let mut revoked_ctx = sample_ctx();
    revoked_ctx.sidecar_generation = 2;
    revoked_ctx.plan_grant_active = false;
    assert_eq!(
        m_revoked.recover_after_restart(&revoked_ctx, Some(&proof)),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );
    assert_eq!(m_revoked.current_index(), 0);
    assert!(m_revoked.pending_reservation().is_none());
    assert_eq!(m_revoked.occupied_capacity_slots(), 1);
    assert_eq!(
        m_revoked
            .submit_research_report("child-1", 1, "rep-revoked")
            .unwrap_err()
            .status_code(),
        401
    );

    // Case 2: Run cancelled before restart recovery -> Blocked(PlanRevokedOrCancelled).
    let mut m_cancelled = setup_reserved();
    let mut cancelled_ctx = sample_ctx();
    cancelled_ctx.sidecar_generation = 2;
    cancelled_ctx.run_cancelled = true;
    assert_eq!(
        m_cancelled.recover_after_restart(&cancelled_ctx, Some(&proof)),
        ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled)
    );
    assert_eq!(m_cancelled.occupied_capacity_slots(), 1);

    // Case 3: Ownership mismatch or failed/blocked task -> Blocked(PolicyOrOwnershipViolation).
    let mut m_ownership = setup_reserved();
    let mut wrong_ctx = sample_ctx();
    wrong_ctx.sidecar_generation = 2;
    wrong_ctx.source_worktree_binding_digest = ALT_WORKTREE_DIGEST.into();
    assert_eq!(
        m_ownership.recover_after_restart(&wrong_ctx, Some(&proof)),
        ContinuationSlotState::Blocked(BlockReason::PolicyOrOwnershipViolation)
    );
    assert_eq!(m_ownership.occupied_capacity_slots(), 1);
}

#[test]
fn authorize_exact_resume_rejects_revoked_plan_or_ownership_mismatch_while_active() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.state(), ContinuationSlotState::Active);

    // Revoked plan grant denies exact resume even before state transitions to Blocked.
    let mut revoked_ctx = sample_ctx();
    revoked_ctx.plan_grant_active = false;
    assert_eq!(
        machine.authorize_exact_resume("child-0", &revoked_ctx),
        Err(ContinuationError::PlanRevokedOrCancelled)
    );
    assert_eq!(machine.active_session().launch_generation, 1);
    assert!(!machine.active_session().capabilities_active);

    // Ownership mismatch also fails closed without mutating session state.
    let mut wrong_ctx = sample_ctx();
    wrong_ctx.source_worktree_binding_digest = ALT_WORKTREE_DIGEST.into();
    assert_eq!(
        machine
            .authorize_exact_resume("child-0", &wrong_ctx)
            .unwrap_err()
            .status_code(),
        409
    );
    assert_eq!(machine.active_session().launch_generation, 1);
    assert!(!machine.active_session().capabilities_active);
    assert_eq!(
        machine
            .submit_research_report("child-0", 1, "late-report")
            .unwrap_err()
            .status_code(),
        401
    );
}

#[test]
fn request_continuation_rejects_oversized_envelope_before_idempotency_and_fingerprinting() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let caller = ContinuationCaller::Child {
        child_session_id: "child-0".into(),
        launch_generation: 1,
        expected_task_version: 7,
    };
    let oversized = vec![b' '; MAX_HANDOVER_ENVELOPE_BYTES + 1];

    // Oversized envelope rejected with 413 on a fresh slot.
    let err = machine
        .request_continuation(&caller, &oversized, &ctx)
        .unwrap_err();
    assert_eq!(err.status_code(), 413);
    assert_eq!(machine.state(), ContinuationSlotState::Active);

    // Commit a valid handover on slot 0, then send an oversized payload to the same slot:
    // MUST still return 413 (size bound enforced BEFORE fingerprinting / idempotency lookup,
    // which would otherwise hash the oversized payload and return 409 Conflict).
    let valid_env = orchestrated_envelope("ho-size-ok", "child-0", 0, 1, "Continue");
    machine
        .request_continuation(&caller, &valid_env, &ctx)
        .unwrap();
    let err = machine
        .request_continuation(&caller, &oversized, &ctx)
        .unwrap_err();
    assert_eq!(err.status_code(), 413);
}

#[test]
fn authorize_exact_resume_rechecks_live_child_capacity_before_restoring_capabilities() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 2,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    assert_eq!(machine.occupied_capacity_slots(), 0);

    // Out-of-bounds live-child ceiling fails closed.
    let mut bad_ceiling = sample_ctx();
    bad_ceiling.live_child_ceiling = 0;
    assert!(matches!(
        machine.authorize_exact_resume("child-0", &bad_ceiling),
        Err(ContinuationError::Invalid(_))
    ));
    assert_eq!(machine.active_session().launch_generation, 1);
    assert!(!machine.active_session().capabilities_active);

    // Ceiling full via other live children/reservations -> CapacityExhausted, no state mutation.
    let mut full_ctx = sample_ctx();
    full_ctx.live_child_ceiling = 2;
    full_ctx.other_live_children_and_reservations = 2;
    assert_eq!(
        machine.authorize_exact_resume("child-0", &full_ctx),
        Err(ContinuationError::CapacityExhausted)
    );
    assert_eq!(machine.active_session().launch_generation, 1);
    assert!(!machine.active_session().capabilities_active);
    assert!(machine.active_session().terminal_exit_observed);
    assert_eq!(machine.occupied_capacity_slots(), 0);

    // Once capacity frees up (1 other + 1 resumed <= 2), exact resume succeeds.
    full_ctx.other_live_children_and_reservations = 1;
    let resumed = machine
        .authorize_exact_resume("child-0", &full_ctx)
        .unwrap();
    assert_eq!(resumed.launch_generation, 2);
    assert!(resumed.capabilities_active);
    assert_eq!(machine.occupied_capacity_slots(), 1);

    // When this session already occupies a slot (not exited), exact resume does not double-count
    // its slot: 1 other + 1 already-occupied <= 2 succeeds, while 2 others + 1 > 2 fails.
    let resumed_again = machine
        .authorize_exact_resume("child-0", &full_ctx)
        .unwrap();
    assert_eq!(resumed_again.launch_generation, 3);
    full_ctx.other_live_children_and_reservations = 2;
    assert_eq!(
        machine.authorize_exact_resume("child-0", &full_ctx),
        Err(ContinuationError::CapacityExhausted)
    );
    assert_eq!(machine.active_session().launch_generation, 3);
}

#[test]
fn user_ui_checkpoint_exact_retry_succeeds_after_successor_attachment_and_restart_recovery() {
    let policy = ContinuationPolicy {
        enabled: true,
        mode: ContinuationMode::ManualOnly,
        max_continuations: 3,
    };
    let mut machine = ContinuationMachine::new(
        sample_identity(),
        policy,
        None,
        None,
        "cont-0".into(),
        "child-0".into(),
        1,
    )
    .unwrap();
    let ctx = sample_ctx();
    let ui_caller = ContinuationCaller::UserUi {
        expected_task_version: 7,
    };

    // Slot 0: UserUi commits checkpoint, predecessor exits, successor 1 attaches.
    let env0 = orchestrated_envelope("ho-ui-slot-0", "child-0", 0, 1, "Continue slot 1");
    let receipt0 = machine
        .request_continuation(&ui_caller, &env0, &ctx)
        .unwrap();
    assert_eq!(receipt0.continuation_index, 0);
    machine.observe_predecessor_exit("child-0", 1).unwrap();
    machine
        .reserve_successor(1, ReserveTrigger::ManualQuiescenceAck, "cont-1", &ctx)
        .unwrap();
    let bytes0 = machine.committed_handovers()[0].canonical_bytes().unwrap();
    machine
        .attach_successor_child("child-1", None, &bytes0, &ctx)
        .unwrap();
    assert_eq!(machine.current_index(), 1);
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorActive);

    // Exact UI retry of slot 0 after attachment returns stored slot 0 receipt without mutating slot 1.
    let retry0 = machine
        .request_continuation(&ui_caller, &env0, &ctx)
        .unwrap();
    assert_eq!(retry0, receipt0);
    assert_eq!(machine.current_index(), 1);
    assert_eq!(machine.state(), ContinuationSlotState::SuccessorActive);
    assert_eq!(machine.committed_handovers().len(), 1);

    // Slot 1: UserUi commits a distinct checkpoint; slot 0 exact retry STILL returns receipt0,
    // while a conflicting payload for slot 0 fails closed with 409.
    let env1 = orchestrated_envelope("ho-ui-slot-1", "child-1", 1, 1, "Continue slot 2");
    let receipt1 = machine
        .request_continuation(&ui_caller, &env1, &ctx)
        .unwrap();
    assert_eq!(receipt1.continuation_index, 1);
    assert_eq!(
        machine
            .request_continuation(&ui_caller, &env0, &ctx)
            .unwrap(),
        receipt0
    );
    let env0_conflict =
        orchestrated_envelope("ho-ui-slot-0", "child-0", 0, 1, "Conflicting slot 0");
    assert_eq!(
        machine
            .request_continuation(&ui_caller, &env0_conflict, &ctx)
            .unwrap_err()
            .status_code(),
        409
    );

    // Advance to slot 2 via restart recovery and verify slot 1 exact UI retry still returns receipt1.
    machine.observe_predecessor_exit("child-1", 1).unwrap();
    machine
        .reserve_successor(2, ReserveTrigger::ManualQuiescenceAck, "cont-2", &ctx)
        .unwrap();
    let mut restart_ctx = ctx.clone();
    restart_ctx.sidecar_generation = 2;
    let proof2 = VerifiedChildAttachment {
        reservation_id: "res-task-impl-01".into(),
        continuation_index: 2,
        continuation_id: "cont-2".into(),
        configuration_digest: CONFIG_DIGEST.into(),
        child_session_id: "child-2".into(),
        native_session_id: Some("native-2".into()),
        launch_generation: 1,
    };
    assert_eq!(
        machine.recover_after_restart(&restart_ctx, Some(&proof2)),
        ContinuationSlotState::SuccessorActive
    );
    assert_eq!(machine.current_index(), 2);
    assert_eq!(
        machine
            .request_continuation(&ui_caller, &env1, &restart_ctx)
            .unwrap(),
        receipt1
    );
}
