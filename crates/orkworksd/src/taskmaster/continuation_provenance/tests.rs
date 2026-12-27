use super::evaluation::{
    AssignmentResultCandidateV2, AuthorityGeneration, CandidateStatus, ChildAssignmentIdentity,
    CriterionVerdict, EvaluatedCriterion, EvaluationProvenanceState, LearningDescriptiveMetadata,
    OutputDeclarationSpec, OutputEntry, OutputSourceVariant, OverallResult, ResultPredecessor,
    TimeCostEvidence, ASSIGNMENT_RESULT_V1_DOMAIN, ASSIGNMENT_RESULT_V2_DOMAIN,
    RESULT_CANDIDATE_V1_DOMAIN, RESULT_CANDIDATE_V2_DOMAIN,
};
use super::report_stream::{
    project_legacy_v1_report, FindingClassification, ReportAuthorKind, ReportEvidenceReference,
    ReportFinding, ReportStreamV2State, ResearchReportStreamKeyV2, ResearchReportV2Draft,
    EVIDENCE_SOURCE_V2_DOMAIN, RESEARCH_REPORT_V1_DOMAIN, RESEARCH_REPORT_V2_DOMAIN,
    STREAM_KEY_V2_DOMAIN,
};
use super::{
    domain_digest, ContinuationFence, ContinuationProducerProvenance, ProvenanceError,
    MAX_CANDIDATE_SUBMISSIONS, MAX_CONTINUATIONS, MAX_REPORT_VERSIONS, MAX_RESULT_REVISIONS,
};
use serde_json::{json, Value};

fn hex64(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn sample_stream_key() -> ResearchReportStreamKeyV2 {
    ResearchReportStreamKeyV2 {
        workspace_id: "workspace-1".into(),
        run_id: "run-1".into(),
        plan_id: "plan-research-1".into(),
        plan_revision: 1,
        task_id: "task-research-1".into(),
        reservation_id: "res-1".into(),
        configuration_digest: hex64('a'),
    }
}

fn sample_report_draft(report_id: &str, version: u32, answer: &str) -> ResearchReportV2Draft {
    ResearchReportV2Draft {
        report_id: report_id.into(),
        report_version: version,
        question_ids: vec!["q1".into()],
        findings: vec![ReportFinding {
            question_ids: vec!["q1".into()],
            answer: answer.into(),
            evidence_reference_ids: vec!["ref-1".into()],
            classification: FindingClassification::Established,
        }],
        uncertainties: vec![],
        blockers: vec![],
        evidence_references: vec![ReportEvidenceReference::File {
            id: "ref-1".into(),
            path: "crates/orkworksd/src/main.rs".into(),
            revision: "deadbeef".into(),
            location: "L1-L10".into(),
            excerpt_digest: hex64('b'),
        }],
        recommendations: vec!["Proceed with bounded continuation.".into()],
        limitations: vec![],
    }
}

fn sample_assignment_identity() -> ChildAssignmentIdentity {
    ChildAssignmentIdentity {
        kind: "child".into(),
        workspace_id: "workspace-1".into(),
        run_id: "run-1".into(),
        plan_id: "plan-exec-1".into(),
        plan_revision: 1,
        task_id: "task-exec-1".into(),
        task_version: 7,
        reservation_id: "res-exec-1".into(),
        parent_session_id: "parent-1".into(),
        child_session_id: "child-slot-0".into(),
        configuration_id: "cfg-1".into(),
        configuration_digest: hex64('c'),
    }
}

fn path_output(id: &str, path: &str, digest_ch: char) -> OutputEntry {
    OutputEntry::Present {
        declaration_id: id.into(),
        declaration_kind: "workspace_changes".into(),
        source: OutputSourceVariant::WorkspacePath { path: path.into() },
        size_bytes: 128,
        content_digest: hex64(digest_ch),
    }
}

fn artifact_output(id: &str, artifact_id: &str, version: u64, digest_ch: char) -> OutputEntry {
    OutputEntry::Present {
        declaration_id: id.into(),
        declaration_kind: "verification_report".into(),
        source: OutputSourceVariant::ServerArtifact {
            artifact_id: artifact_id.into(),
            version,
        },
        size_bytes: 256,
        content_digest: hex64(digest_ch),
    }
}

#[test]
fn v2_report_stream_key_anchors_on_logical_reservation_and_shares_eight_version_cap() {
    let key = sample_stream_key();
    let key_digest = key.digest().expect("valid v2 stream key digest");
    assert_eq!(key_digest.len(), 64);
    let (expected_key_digest, _) =
        domain_digest(STREAM_KEY_V2_DOMAIN, &key).expect("canonical key digest");
    assert_eq!(key_digest, expected_key_digest);

    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut stream = ReportStreamV2State::new(key.clone(), vec!["q1".into()]).unwrap();

    // Slot 0 submits versions 1..=3.
    let slot0 = fence.active_provenance.clone();
    for v in 1..=3 {
        let prev_head = stream.head();
        let receipt = stream
            .submit_child_report(
                &fence,
                &slot0,
                &sidecar_gen,
                &format!("idem-s0-v{v}"),
                prev_head.as_ref(),
                &sample_report_draft("rep-1", v, &format!("slot0 finding v{v}")),
            )
            .expect("slot 0 submission succeeds");
        assert!(!receipt.idempotent_replay);
        assert_eq!(receipt.report.schema_version, 2);
        assert_eq!(receipt.report.author.kind, ReportAuthorKind::Child);
        assert_eq!(receipt.report.producer_provenance(), slot0);
        assert_eq!(receipt.evidence_source.schema_version, 2);
        assert_eq!(
            receipt.evidence_source.report_identity.continuation_index,
            0
        );
        let (expected_ev_key, _) =
            domain_digest(EVIDENCE_SOURCE_V2_DOMAIN, &receipt.evidence_source).unwrap();
        assert_eq!(receipt.evidence_source_key, expected_ev_key);
    }

    // Exact retry on slot 0 returns stored receipt without consuming another version.
    let prev_v2_head = stream.versions[1].head();
    let replay = stream
        .submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            "idem-s0-v3",
            Some(&prev_v2_head),
            &sample_report_draft("rep-1", 3, "slot0 finding v3"),
        )
        .expect("exact retry succeeds");
    assert!(replay.idempotent_replay);
    assert_eq!(stream.version_count(), 3);

    // Conflicting payload under the same idempotency key fails closed.
    let conflict = stream.submit_child_report(
        &fence,
        &slot0,
        &sidecar_gen,
        "idem-s0-v3",
        Some(&prev_v2_head),
        &sample_report_draft("rep-1", 3, "tampered finding"),
    );
    assert!(matches!(conflict, Err(ProvenanceError::Conflict(_))));
    assert_eq!(stream.version_count(), 3);

    // Rotate to slot 1 and continue the SAME logical report stream (versions 4..=6).
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    assert_eq!(slot1.continuation_index, 1);

    // Wrong reportId cannot bypass the shared stream cap.
    let current_head = stream.head();
    let wrong_id = stream.submit_child_report(
        &fence,
        &slot1,
        &sidecar_gen,
        "idem-s1-wrong-id",
        current_head.as_ref(),
        &sample_report_draft("rep-other", 4, "wrong report id"),
    );
    assert!(matches!(wrong_id, Err(ProvenanceError::Conflict(_))));

    for v in 4..=6 {
        let prev_head = stream.head();
        let receipt = stream
            .submit_child_report(
                &fence,
                &slot1,
                &sidecar_gen,
                &format!("idem-s1-v{v}"),
                prev_head.as_ref(),
                &sample_report_draft("rep-1", v, &format!("slot1 finding v{v}")),
            )
            .expect("slot 1 submission succeeds");
        assert_eq!(receipt.report.producer_provenance(), slot1);
        assert_eq!(
            receipt.evidence_source.report_identity.continuation_index,
            1
        );
    }

    // Rotate to slot 2 and fill versions 7..=8 (the shared 8-version cap).
    let slot2 = fence.rotate("child-slot-2", hex64('4')).unwrap();
    for v in 7..=MAX_REPORT_VERSIONS {
        let prev_head = stream.head();
        let receipt = stream
            .submit_child_report(
                &fence,
                &slot2,
                &sidecar_gen,
                &format!("idem-s2-v{v}"),
                prev_head.as_ref(),
                &sample_report_draft("rep-1", v, &format!("slot2 finding v{v}")),
            )
            .expect("slot 2 submission succeeds up to cap 8");
        assert_eq!(receipt.report.producer_provenance(), slot2);
    }

    // Historical versions retain their original immutable producer provenance.
    assert_eq!(stream.versions[0].continuation_index, 0);
    assert_eq!(stream.versions[0].child_session_id, "child-slot-0");
    assert_eq!(stream.versions[3].continuation_index, 1);
    assert_eq!(stream.versions[3].child_session_id, "child-slot-1");
    assert_eq!(stream.versions[6].continuation_index, 2);
    assert_eq!(stream.versions[6].child_session_id, "child-slot-2");

    // Version 9 fails closed without mutating head or wrapping.
    let head_at_cap = stream.head().unwrap();
    let overflow = stream.submit_child_report(
        &fence,
        &slot2,
        &sidecar_gen,
        "idem-s2-v9",
        Some(&head_at_cap),
        &sample_report_draft("rep-1", 9, "exceeds shared cap"),
    );
    assert!(matches!(overflow, Err(ProvenanceError::LimitExhausted(_))));
    assert_eq!(stream.version_count(), MAX_REPORT_VERSIONS as usize);
    assert_eq!(stream.head(), Some(head_at_cap));
}

#[test]
fn v2_report_stream_rejects_fenced_predecessor_without_mutating_head() {
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut stream = ReportStreamV2State::new(sample_stream_key(), vec!["q1".into()]).unwrap();

    let slot0 = fence.active_provenance.clone();
    let v1 = stream
        .submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            "idem-v1",
            None,
            &sample_report_draft("rep-1", 1, "initial"),
        )
        .unwrap();

    // Rotate to slot 1: slot 0 is permanently fenced.
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    let head_before = stream.head().unwrap();

    // Late submission from fenced predecessor slot 0 fails before CAS/idempotency.
    let late = stream.submit_child_report(
        &fence,
        &slot0,
        &sidecar_gen,
        "idem-late-v2",
        Some(&head_before),
        &sample_report_draft("rep-1", 2, "stale predecessor write"),
    );
    assert!(matches!(late, Err(ProvenanceError::FencedPredecessor(_))));
    assert_eq!(stream.head(), Some(head_before.clone()));
    assert_eq!(stream.version_count(), 1);

    // Even an exact replay using slot 0's prior idempotency key is rejected once fenced.
    let late_replay = stream.submit_child_report(
        &fence,
        &slot0,
        &sidecar_gen,
        "idem-v1",
        None,
        &sample_report_draft("rep-1", 1, "initial"),
    );
    assert!(matches!(
        late_replay,
        Err(ProvenanceError::FencedPredecessor(_))
    ));
    assert_eq!(stream.head(), Some(v1.head.clone()));

    // Mismatched sidecar generation on active slot 1 is also rejected.
    let bad_sidecar = stream.submit_child_report(
        &fence,
        &slot1,
        &hex64('f'),
        "idem-bad-sidecar",
        Some(&head_before),
        &sample_report_draft("rep-1", 2, "wrong sidecar"),
    );
    assert!(matches!(
        bad_sidecar,
        Err(ProvenanceError::FencedPredecessor(_))
    ));
    assert_eq!(stream.version_count(), 1);

    // Active slot 1 succeeds and verifies its v2 digest domain.
    let v2 = stream
        .submit_child_report(
            &fence,
            &slot1,
            &sidecar_gen,
            "idem-slot1-v2",
            Some(&head_before),
            &sample_report_draft("rep-1", 2, "successor update"),
        )
        .unwrap();
    assert_eq!(v2.report.continuation_index, 1);
    assert!(v2.report.validate_digest().is_ok());
    assert_ne!(RESEARCH_REPORT_V2_DOMAIN, RESEARCH_REPORT_V1_DOMAIN);
}

#[test]
fn continuation_fence_enforces_hard_cap_four_and_distinct_session_identities() {
    let mut fence = ContinuationFence::new("child-0", hex64('0'), hex64('9')).unwrap();
    for next in 1..=MAX_CONTINUATIONS {
        // Reusing a fenced session ID or launch generation must fail closed.
        let reuse_session = fence.rotate("child-0", hex64('e'));
        assert!(matches!(reuse_session, Err(ProvenanceError::Conflict(_))));
        let reuse_gen = fence.rotate(&format!("child-dup-{next}"), hex64('0'));
        assert!(matches!(reuse_gen, Err(ProvenanceError::Conflict(_))));

        let gen_char = char::from_digit(next, 16).unwrap();
        let next_slot = fence
            .rotate(format!("child-{next}"), hex64(gen_char))
            .unwrap();
        assert_eq!(next_slot.continuation_index, next);
    }
    assert_eq!(fence.continuation_count(), MAX_CONTINUATIONS);
    let past_cap = fence.rotate("child-5", hex64('5'));
    assert!(matches!(past_cap, Err(ProvenanceError::LimitExhausted(_))));
}

#[test]
fn v2_evaluation_anchors_assignment_identity_and_records_producer_provenance() {
    let identity = sample_assignment_identity();
    let declarations = vec![
        OutputDeclarationSpec {
            id: "out-diff".into(),
            kind: "workspace_changes".into(),
            is_workspace_path: true,
        },
        OutputDeclarationSpec {
            id: "out-report".into(),
            kind: "verification_report".into(),
            is_workspace_path: false,
        },
    ];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity.clone(), declarations).unwrap();

    // Slot 0 submits and finalizes revision 1.
    let slot0 = fence.active_provenance.clone();
    let c1 = eval
        .submit_candidate(
            &fence,
            &slot0,
            &sidecar_gen,
            "cand-s0-1",
            &ResultPredecessor::NoHead,
            vec![
                path_output("out-diff", "patch.diff", 'a'),
                artifact_output("out-report", "art-1", 1, 'b'),
            ],
        )
        .expect("slot 0 candidate accepted");
    assert_eq!(c1.candidate.schema_version, 2);
    assert_eq!(c1.candidate.assignment_identity, identity);
    assert_eq!(c1.candidate.producer_provenance, slot0);
    assert_eq!(
        c1.candidate.authority_generation.generation,
        slot0.launch_generation
    );
    let (expected_cand_digest, _) =
        domain_digest(RESULT_CANDIDATE_V2_DOMAIN, &c1.candidate).unwrap();
    assert_eq!(c1.candidate_digest, expected_cand_digest);

    let r1 = eval
        .finalize_candidate(&c1.candidate_digest, &[], vec![])
        .expect("slot 0 candidate finalizes");
    assert_eq!(r1.result.schema_version, 2);
    assert_eq!(r1.result.result_revision, 1);
    assert_eq!(r1.result.assignment_identity, identity);
    assert_eq!(r1.result.producer_provenance, slot0);
    assert_eq!(r1.result.candidate_digest, c1.candidate_digest);
    let (expected_res_digest, _) = domain_digest(ASSIGNMENT_RESULT_V2_DOMAIN, &r1.result).unwrap();
    assert_eq!(r1.result_digest, expected_res_digest);

    // Rotate to slot 1: AssignmentIdentity stays anchored to original reservation/slot-0 identity,
    // while producer_provenance records slot 1's (continuationIndex=1, childSessionId, launchGeneration).
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    let pred_r1 = eval.current_result_head();
    let c2 = eval
        .submit_candidate(
            &fence,
            &slot1,
            &sidecar_gen,
            "cand-s1-2",
            &pred_r1,
            vec![
                path_output("out-diff", "patch.diff", 'd'),
                artifact_output("out-report", "art-2", 1, 'e'),
            ],
        )
        .expect("slot 1 candidate accepted");
    assert_eq!(c2.candidate.assignment_identity, identity);
    assert_eq!(c2.candidate.producer_provenance, slot1);
    assert_eq!(c2.candidate.producer_provenance.continuation_index, 1);
    assert_eq!(
        c2.candidate.producer_provenance.child_session_id,
        "child-slot-1"
    );

    let r2 = eval
        .finalize_candidate(
            &c2.candidate_digest,
            &["out-diff"],
            vec![TimeCostEvidence::Elapsed {
                elapsed_milliseconds: 1200,
                authority_generation: AuthorityGeneration {
                    kind: "child-launch".into(),
                    sidecar_generation: sidecar_gen.clone(),
                    generation: slot1.launch_generation.clone(),
                },
            }],
        )
        .expect("slot 1 candidate finalizes with sidecar-confirmed missing output");
    assert_eq!(r2.result.result_revision, 2);
    assert_eq!(r2.result.assignment_identity, identity);
    assert_eq!(r2.result.producer_provenance, slot1);
    assert!(matches!(
        &r2.result.outputs[0],
        OutputEntry::Missing { declaration_id, .. } if declaration_id == "out-diff"
    ));
    // Historical result 1 still preserves slot 0 provenance untouched.
    assert_eq!(eval.finalized_results[0].result.producer_provenance, slot0);
    assert_eq!(eval.finalized_results[1].result.producer_provenance, slot1);
}

#[test]
fn rotation_supersedes_unfinalized_path_backed_predecessor_candidates_and_rejects_fenced_writes() {
    let identity = sample_assignment_identity();
    let declarations = vec![OutputDeclarationSpec {
        id: "out-diff".into(),
        kind: "workspace_changes".into(),
        is_workspace_path: true,
    }];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity, declarations).unwrap();

    // Slot 0 submits an unfinalized path-backed candidate.
    let slot0 = fence.active_provenance.clone();
    let pending_c1 = eval
        .submit_candidate(
            &fence,
            &slot0,
            &sidecar_gen,
            "cand-pending-0",
            &ResultPredecessor::NoHead,
            vec![path_output("out-diff", "patch.diff", 'a')],
        )
        .unwrap();
    assert_eq!(eval.candidates[0].status, CandidateStatus::Pending);

    // Rotate 0 -> 1: unfinalized path-backed predecessor candidate is superseded.
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    let superseded = eval.on_rotation(slot1.continuation_index);
    assert_eq!(superseded, vec![pending_c1.candidate_digest.clone()]);
    assert_eq!(
        eval.candidates[0].status,
        CandidateStatus::SupersededOnRotation {
            superseded_by_continuation_index: 1
        }
    );

    // Attempting to finalize the superseded candidate fails closed without mutating result head.
    let late_finalize = eval.finalize_candidate(&pending_c1.candidate_digest, &[], vec![]);
    assert!(matches!(late_finalize, Err(ProvenanceError::Conflict(_))));
    assert_eq!(eval.current_result_head(), ResultPredecessor::NoHead);
    assert!(eval.finalized_results.is_empty());

    // Late submission from fenced predecessor slot 0 fails closed without consuming quota or mutating heads.
    let count_before = eval.accepted_candidate_count();
    let late_submit = eval.submit_candidate(
        &fence,
        &slot0,
        &sidecar_gen,
        "cand-late-0",
        &ResultPredecessor::NoHead,
        vec![path_output("out-diff", "patch.diff", 'b')],
    );
    assert!(matches!(
        late_submit,
        Err(ProvenanceError::FencedPredecessor(_))
    ));
    assert_eq!(eval.accepted_candidate_count(), count_before);
    assert_eq!(eval.current_result_head(), ResultPredecessor::NoHead);

    // Active successor slot 1 submits and finalizes cleanly.
    let succ_c2 = eval
        .submit_candidate(
            &fence,
            &slot1,
            &sidecar_gen,
            "cand-succ-1",
            &ResultPredecessor::NoHead,
            vec![path_output("out-diff", "patch.diff", 'c')],
        )
        .unwrap();
    assert_eq!(succ_c2.candidate_number, 2);
    let finalized = eval
        .finalize_candidate(&succ_c2.candidate_digest, &[], vec![])
        .unwrap();
    assert_eq!(finalized.result.result_revision, 1);
    assert_eq!(finalized.result.producer_provenance, slot1);
}

#[test]
fn rotation_does_not_invalidate_pending_artifact_only_candidate_or_already_finalized_results() {
    let identity = sample_assignment_identity();
    let declarations = vec![OutputDeclarationSpec {
        id: "out-report".into(),
        kind: "verification_report".into(),
        is_workspace_path: false,
    }];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity, declarations).unwrap();

    let slot0 = fence.active_provenance.clone();
    let pending_art = eval
        .submit_candidate(
            &fence,
            &slot0,
            &sidecar_gen,
            "cand-art-0",
            &ResultPredecessor::NoHead,
            vec![artifact_output("out-report", "art-immutable", 1, 'a')],
        )
        .unwrap();
    assert!(!pending_art.candidate.is_path_backed());

    // Rotating to slot 1 does NOT supersede an immutable artifact-only pending candidate.
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    let superseded = eval.on_rotation(slot1.continuation_index);
    assert!(superseded.is_empty());
    assert_eq!(eval.candidates[0].status, CandidateStatus::Pending);

    // It can still finalize cleanly with slot 0's immutable provenance preserved.
    let finalized = eval
        .finalize_candidate(&pending_art.candidate_digest, &[], vec![])
        .unwrap();
    assert_eq!(finalized.result.producer_provenance, slot0);
    assert_eq!(finalized.result.result_revision, 1);
}

#[test]
fn v2_evaluation_shares_thirty_two_candidate_and_revision_caps_across_continuations() {
    let identity = sample_assignment_identity();
    let declarations = vec![OutputDeclarationSpec {
        id: "out-diff".into(),
        kind: "workspace_changes".into(),
        is_workspace_path: true,
    }];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity, declarations).unwrap();

    // Consume 32 candidate slots across 4 rotations (8 per continuation slot), mixing
    // finalized results and superseded/rejected candidates.
    let mut total_submitted = 0u32;
    for slot_idx in 0..=3u32 {
        if slot_idx > 0 {
            let gen_ch = char::from_digit(slot_idx + 2, 16).unwrap();
            let next = fence
                .rotate(format!("child-slot-{slot_idx}"), hex64(gen_ch))
                .unwrap();
            eval.on_rotation(next.continuation_index);
        }
        for step in 0..8u32 {
            // Each new candidate in the same slot requires a distinct launch generation (resume)
            // after the first submission per #744's one-candidate-per-authority-generation rule.
            if step > 0 {
                let gen_hex = format!("{slot_idx:02x}{step:02x}{}", "a".repeat(60));
                fence.resume_active_slot(gen_hex.clone()).unwrap();
                eval.on_exact_resume(&gen_hex);
            }
            let active = fence.active_provenance.clone();
            let pred = eval.current_result_head();
            total_submitted += 1;
            let receipt = eval
                .submit_candidate(
                    &fence,
                    &active,
                    &sidecar_gen,
                    &format!("cand-{total_submitted}"),
                    &pred,
                    vec![path_output("out-diff", "patch.diff", 'a')],
                )
                .expect("candidate within shared 32 cap accepted");
            assert_eq!(receipt.candidate_number, total_submitted);
            if step == 7 {
                // Leave last one pending on slot 0..2 to be superseded by rotation; reject on slot 3.
                if slot_idx == 3 {
                    eval.reject_candidate(&receipt.candidate_digest, "stale snapshot")
                        .unwrap();
                }
            } else {
                eval.finalize_candidate(&receipt.candidate_digest, &[], vec![])
                    .unwrap();
            }
        }
    }

    assert_eq!(eval.accepted_candidate_count(), MAX_CANDIDATE_SUBMISSIONS);
    assert_eq!(eval.finalized_results.len(), 28);
    assert!(eval.finalized_results.len() <= MAX_RESULT_REVISIONS as usize);

    // 33rd candidate after rotating to slot 4 must fail closed without mutating head or count.
    let slot4 = fence.rotate("child-slot-4", hex64('9')).unwrap();
    eval.on_rotation(slot4.continuation_index);
    let head_at_cap = eval.current_result_head();
    let overflow = eval.submit_candidate(
        &fence,
        &slot4,
        &sidecar_gen,
        "cand-33",
        &head_at_cap,
        vec![path_output("out-diff", "patch.diff", 'f')],
    );
    assert!(matches!(overflow, Err(ProvenanceError::LimitExhausted(_))));
    assert_eq!(eval.accepted_candidate_count(), MAX_CANDIDATE_SUBMISSIONS);
    assert_eq!(eval.current_result_head(), head_at_cap);
}

#[test]
fn v1_legacy_report_and_evaluation_project_as_continuation_zero_without_rehashing() {
    // Load REAL retained v1 contract vectors from docs/validation/child-source-vectors.json!
    let packet: Value = serde_json::from_str(include_str!(
        "../../../../../docs/validation/child-source-vectors.json"
    ))
    .expect("load retained v1 child-source vectors");

    // 1. Legacy v1 #742 research report
    let v1_report = &packet["snapshot"]["evidence"][0]["report"];
    let workspace_id = packet["reportContext"]["profile"]["stream"]["workspaceId"]
        .as_str()
        .unwrap();
    let expected_v1_report_digest = v1_report["contentDigest"].as_str().unwrap();

    let projected_report =
        project_legacy_v1_report(workspace_id, v1_report).expect("project v1 report");
    assert!(!projected_report.rehashed);
    assert_eq!(
        projected_report.original_v1_content_digest,
        expected_v1_report_digest
    );
    assert_eq!(projected_report.producer_provenance.continuation_index, 0);
    assert_eq!(
        projected_report.producer_provenance.child_session_id,
        v1_report["childSessionId"].as_str().unwrap()
    );
    assert_eq!(
        projected_report.producer_provenance.launch_generation,
        v1_report["launchGeneration"].as_str().unwrap()
    );
    assert_eq!(
        projected_report.logical_stream_key.reservation_id,
        v1_report["reservationId"].as_str().unwrap()
    );

    // Confirm v1 digest was verified directly under v1 domain, NOT rehashed under v2.
    let mut report_without_digest = v1_report.clone();
    report_without_digest
        .as_object_mut()
        .unwrap()
        .remove("contentDigest");
    let (v1_check, _) = domain_digest(RESEARCH_REPORT_V1_DOMAIN, &report_without_digest).unwrap();
    assert_eq!(v1_check, expected_v1_report_digest);

    // 2. Legacy v1 #744 finalized AssignmentResult from the retained vector
    let v1_result = &packet["snapshot"]["result"];
    let (expected_v1_result_digest, _) =
        domain_digest(ASSIGNMENT_RESULT_V1_DOMAIN, v1_result).unwrap();
    let projected_result =
        super::evaluation::project_legacy_v1_result(v1_result).expect("project v1 result");
    assert!(!projected_result.rehashed);
    assert_eq!(
        projected_result.original_v1_result_digest,
        expected_v1_result_digest
    );
    assert_eq!(projected_result.producer_provenance.continuation_index, 0);
    assert_eq!(
        projected_result.producer_provenance.child_session_id,
        v1_result["assignmentIdentity"]["childSessionId"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        projected_result.producer_provenance.launch_generation,
        v1_result["authorityGeneration"]["generation"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        projected_result.result_revision,
        v1_result["resultRevision"].as_u64().unwrap() as u32
    );

    // 3. Legacy v1 #744 AssignmentResultCandidate (derived from v1_result fields)
    let v1_candidate = json!({
        "schemaVersion": 1,
        "assignmentIdentity": v1_result["assignmentIdentity"],
        "predecessor": v1_result["predecessor"],
        "authorityGeneration": v1_result["authorityGeneration"],
        "outputs": v1_result["outputs"],
    });
    let (expected_v1_cand_digest, _) =
        domain_digest(RESULT_CANDIDATE_V1_DOMAIN, &v1_candidate).unwrap();
    let projected_cand =
        super::evaluation::project_legacy_v1_candidate(&v1_candidate).expect("project v1 cand");
    assert!(!projected_cand.rehashed);
    assert_eq!(
        projected_cand.original_v1_candidate_digest,
        expected_v1_cand_digest
    );
    assert_eq!(projected_cand.producer_provenance.continuation_index, 0);
    assert_eq!(
        projected_cand.producer_provenance.child_session_id,
        v1_result["assignmentIdentity"]["childSessionId"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        projected_cand.producer_provenance.launch_generation,
        v1_result["authorityGeneration"]["generation"]
            .as_str()
            .unwrap()
    );
}

#[test]
fn learning_projection_records_descriptive_continuation_count_without_scoring_impact() {
    let identity = sample_assignment_identity();
    let passing_criteria = vec![
        EvaluatedCriterion {
            criterion_id: "C1".into(),
            required: true,
            verdict: CriterionVerdict::Satisfied,
        },
        EvaluatedCriterion {
            criterion_id: "C2".into(),
            required: true,
            verdict: CriterionVerdict::Satisfied,
        },
        EvaluatedCriterion {
            criterion_id: "O1".into(),
            required: false,
            verdict: CriterionVerdict::Unassessed,
        },
    ];

    let baseline = super::evaluation::project_learning_observation(
        identity.clone(),
        1,
        &passing_criteria,
        Some(3),
        LearningDescriptiveMetadata {
            continuation_count: 0,
            elapsed_milliseconds: Some(15_000),
            cost_micro_usd: Some(42_000),
            mixed_tool_failover: false,
        },
    )
    .expect("v1/single-session learning projection succeeds");
    assert_eq!(
        baseline.scoring.overall_result,
        OverallResult::MeetsRequirements
    );
    assert_eq!(baseline.scoring.completeness_percent, Some(100));
    assert_eq!(baseline.scoring.quality_rating, Some(3));
    assert!(baseline.scoring.eligible_for_learning);
    assert_eq!(baseline.descriptive_metadata.continuation_count, 0);

    // Varying continuationCount across 1..=MAX_CONTINUATIONS must NEVER change #744/#745 scoring.
    for count in 1..=MAX_CONTINUATIONS {
        let rotated = super::evaluation::project_learning_observation(
            identity.clone(),
            1,
            &passing_criteria,
            Some(3),
            LearningDescriptiveMetadata {
                continuation_count: count,
                elapsed_milliseconds: Some(15_000 * u64::from(count + 1)),
                cost_micro_usd: Some(42_000 * u64::from(count + 1)),
                mixed_tool_failover: false,
            },
        )
        .expect("rotated learning projection succeeds");
        assert_eq!(rotated.scoring, baseline.scoring);
        assert_eq!(rotated.descriptive_metadata.continuation_count, count);
    }

    // Known required failure produces NeedsRework identically regardless of continuationCount.
    let failing_criteria = vec![
        EvaluatedCriterion {
            criterion_id: "C1".into(),
            required: true,
            verdict: CriterionVerdict::Satisfied,
        },
        EvaluatedCriterion {
            criterion_id: "C2".into(),
            required: true,
            verdict: CriterionVerdict::Unsatisfied,
        },
    ];
    let fail_0 = super::evaluation::project_learning_observation(
        identity.clone(),
        1,
        &failing_criteria,
        Some(1),
        LearningDescriptiveMetadata {
            continuation_count: 0,
            elapsed_milliseconds: None,
            cost_micro_usd: None,
            mixed_tool_failover: false,
        },
    )
    .unwrap();
    let fail_4 = super::evaluation::project_learning_observation(
        identity.clone(),
        1,
        &failing_criteria,
        Some(1),
        LearningDescriptiveMetadata {
            continuation_count: 4,
            elapsed_milliseconds: None,
            cost_micro_usd: None,
            mixed_tool_failover: false,
        },
    )
    .unwrap();
    assert_eq!(fail_0.scoring.overall_result, OverallResult::NeedsRework);
    assert_eq!(fail_0.scoring.completeness_percent, Some(50));
    assert_eq!(fail_0.scoring, fail_4.scoring);
    assert_eq!(fail_4.descriptive_metadata.continuation_count, 4);

    // Out-of-range continuationCount (> MAX_CONTINUATIONS) fails closed.
    let invalid = super::evaluation::project_learning_observation(
        identity,
        1,
        &passing_criteria,
        Some(3),
        LearningDescriptiveMetadata {
            continuation_count: MAX_CONTINUATIONS + 1,
            elapsed_milliseconds: None,
            cost_micro_usd: None,
            mixed_tool_failover: false,
        },
    );
    assert!(matches!(invalid, Err(ProvenanceError::InvalidInput(_))));
}

#[test]
fn v2_candidate_validates_invariant_matching_launch_generation_and_path_detection() {
    let mut candidate = AssignmentResultCandidateV2 {
        schema_version: 2,
        assignment_identity: sample_assignment_identity(),
        predecessor: ResultPredecessor::NoHead,
        authority_generation: AuthorityGeneration {
            kind: "child-launch".into(),
            sidecar_generation: hex64('1'),
            generation: hex64('2'),
        },
        producer_provenance: ContinuationProducerProvenance {
            continuation_index: 1,
            child_session_id: "child-slot-1".into(),
            launch_generation: hex64('9'), // mismatches authority_generation.generation!
            producer_configuration_digest: None,
            failover_grant_id: None,
        },
        outputs: vec![path_output("out-diff", "patch.diff", 'a')],
    };
    assert!(candidate.is_path_backed());
    let err = candidate
        .digest()
        .expect_err("mismatched generation rejected");
    assert!(matches!(
        err,
        ProvenanceError::InvalidInput(ref msg) if msg.contains("launchGeneration")
    ));

    // Aligning launch_generation makes the exact same candidate valid.
    candidate.producer_provenance.launch_generation = hex64('2');
    let digest = candidate.digest().expect("matching generation succeeds");
    assert_eq!(digest.len(), 64);
}

#[test]
fn v2_evaluation_enforces_shared_thirty_two_result_revision_cap_and_mixed_path_superseding() {
    let identity = sample_assignment_identity();
    let declarations = vec![
        OutputDeclarationSpec {
            id: "out-diff".into(),
            kind: "workspace_changes".into(),
            is_workspace_path: true,
        },
        OutputDeclarationSpec {
            id: "out-report".into(),
            kind: "verification_report".into(),
            is_workspace_path: false,
        },
    ];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity.clone(), declarations.clone()).unwrap();

    // Mixed path + server-artifact pending candidate MUST still be superseded on rotation.
    let slot0 = fence.active_provenance.clone();
    let mixed = eval
        .submit_candidate(
            &fence,
            &slot0,
            &sidecar_gen,
            "cand-mixed-0",
            &ResultPredecessor::NoHead,
            vec![
                path_output("out-diff", "patch.diff", 'a'),
                artifact_output("out-report", "art-mixed", 1, 'b'),
            ],
        )
        .unwrap();
    assert!(mixed.candidate.is_path_backed());
    let slot1 = fence.rotate("child-slot-1", hex64('3')).unwrap();
    let superseded = eval.on_rotation(slot1.continuation_index);
    assert_eq!(superseded, vec![mixed.candidate_digest.clone()]);
    assert!(matches!(
        eval.finalize_candidate(&mixed.candidate_digest, &[], vec![]),
        Err(ProvenanceError::Conflict(_))
    ));

    // Fresh logical assignment exercising all 32 finalized result revisions across continuations.
    let mut fence2 =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval2 = EvaluationProvenanceState::new(identity, declarations).unwrap();
    for rev in 1..=MAX_RESULT_REVISIONS {
        if rev == 17 {
            let next = fence2.rotate("child-slot-1", hex64('3')).unwrap();
            eval2.on_rotation(next.continuation_index);
        } else if rev > 1 {
            let gen_hex = format!("{rev:04x}{}", "c".repeat(60));
            fence2.resume_active_slot(gen_hex.clone()).unwrap();
            eval2.on_exact_resume(&gen_hex);
        }
        let active = fence2.active_provenance.clone();
        let pred = eval2.current_result_head();
        let cand = eval2
            .submit_candidate(
                &fence2,
                &active,
                &sidecar_gen,
                &format!("rev-{rev}"),
                &pred,
                vec![
                    path_output("out-diff", "patch.diff", 'a'),
                    artifact_output("out-report", "art-rev", u64::from(rev), 'b'),
                ],
            )
            .unwrap();
        let finalized = eval2
            .finalize_candidate(&cand.candidate_digest, &[], vec![])
            .unwrap();
        assert_eq!(finalized.result.result_revision, rev);
    }
    assert_eq!(eval2.finalized_results.len(), MAX_RESULT_REVISIONS as usize);
    let slot2 = fence2.rotate("child-slot-2", hex64('4')).unwrap();
    let head_32 = eval2.current_result_head();
    let rev33 = eval2.submit_candidate(
        &fence2,
        &slot2,
        &sidecar_gen,
        "rev-33",
        &head_32,
        vec![
            path_output("out-diff", "patch.diff", 'a'),
            artifact_output("out-report", "art-rev", 33, 'b'),
        ],
    );
    assert!(matches!(rev33, Err(ProvenanceError::LimitExhausted(_))));
    assert_eq!(eval2.current_result_head(), head_32);
}

#[test]
fn v2_report_stream_rejects_oversize_report_and_tampered_legacy_v1_digest() {
    let sidecar_gen = hex64('1');
    let fence = ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut stream = ReportStreamV2State::new(sample_stream_key(), vec!["q1".into()]).unwrap();
    let slot0 = fence.active_provenance.clone();

    // 16 recommendations * 2048 bytes = 32768 bytes plus envelope exceeds MAX_REPORT_BYTES (32768).
    let mut oversize_draft = sample_report_draft("rep-big", 1, "big report");
    oversize_draft.recommendations = vec!["x".repeat(2048); 16];
    let err = stream.submit_child_report(
        &fence,
        &slot0,
        &sidecar_gen,
        "idem-big",
        None,
        &oversize_draft,
    );
    assert!(matches!(err, Err(ProvenanceError::Oversize { .. })));
    assert_eq!(stream.version_count(), 0);

    // Tampered v1 report contentDigest fails closed rather than silently projecting.
    let packet: Value = serde_json::from_str(include_str!(
        "../../../../../docs/validation/child-source-vectors.json"
    ))
    .unwrap();
    let mut tampered = packet["snapshot"]["evidence"][0]["report"].clone();
    tampered["contentDigest"] = json!(hex64('0'));
    let workspace_id = packet["reportContext"]["profile"]["stream"]["workspaceId"]
        .as_str()
        .unwrap();
    assert!(matches!(
        project_legacy_v1_report(workspace_id, &tampered),
        Err(ProvenanceError::InvalidInput(_))
    ));

    // Deserialized v2 report with malformed provenance/header fields fails validate_digest.
    let valid_v1 = stream
        .submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            "idem-valid-1",
            None,
            &sample_report_draft("rep-ok", 1, "valid report"),
        )
        .unwrap();
    let mut bad_session = valid_v1.report.clone();
    bad_session.child_session_id = "bad/session id".into();
    assert!(matches!(
        bad_session.validate_digest(),
        Err(ProvenanceError::InvalidInput(_))
    ));
    let mut bad_sidecar = valid_v1.report;
    bad_sidecar.sidecar_generation = "not-hex".into();
    assert!(matches!(
        bad_sidecar.validate_digest(),
        Err(ProvenanceError::InvalidInput(_))
    ));
}

#[test]
fn learning_projection_applies_quality_rating_rules_invariantly_across_continuations() {
    let identity = sample_assignment_identity();
    let satisfied_criteria = vec![EvaluatedCriterion {
        criterion_id: "C1".into(),
        required: true,
        verdict: CriterionVerdict::Satisfied,
    }];

    // Below-3 quality establishes NeedsRework even when all required criteria pass,
    // identically across continuationCount = 0..=MAX_CONTINUATIONS.
    for rating in [0u8, 1, 2] {
        let base = super::evaluation::project_learning_observation(
            identity.clone(),
            1,
            &satisfied_criteria,
            Some(rating),
            LearningDescriptiveMetadata {
                continuation_count: 0,
                elapsed_milliseconds: None,
                cost_micro_usd: None,
                mixed_tool_failover: false,
            },
        )
        .unwrap();
        assert_eq!(base.scoring.overall_result, OverallResult::NeedsRework);
        assert_eq!(base.scoring.completeness_percent, Some(100));
        assert!(base.scoring.eligible_for_learning);

        let rotated = super::evaluation::project_learning_observation(
            identity.clone(),
            1,
            &satisfied_criteria,
            Some(rating),
            LearningDescriptiveMetadata {
                continuation_count: MAX_CONTINUATIONS,
                elapsed_milliseconds: None,
                cost_micro_usd: None,
                mixed_tool_failover: false,
            },
        )
        .unwrap();
        assert_eq!(rotated.scoring, base.scoring);
    }

    // Unassessed quality (None) blocks MeetsRequirements and learning eligibility,
    // identically across continuationCount = 0..=MAX_CONTINUATIONS.
    let unassessed_0 = super::evaluation::project_learning_observation(
        identity.clone(),
        1,
        &satisfied_criteria,
        None,
        LearningDescriptiveMetadata {
            continuation_count: 0,
            elapsed_milliseconds: None,
            cost_micro_usd: None,
            mixed_tool_failover: false,
        },
    )
    .unwrap();
    let unassessed_3 = super::evaluation::project_learning_observation(
        identity,
        1,
        &satisfied_criteria,
        None,
        LearningDescriptiveMetadata {
            continuation_count: 3,
            elapsed_milliseconds: None,
            cost_micro_usd: None,
            mixed_tool_failover: false,
        },
    )
    .unwrap();
    assert_eq!(
        unassessed_0.scoring.overall_result,
        OverallResult::Unassessed
    );
    assert!(!unassessed_0.scoring.eligible_for_learning);
    assert_eq!(unassessed_0.scoring, unassessed_3.scoring);
}

#[test]
fn exact_resume_supersedes_pending_artifact_only_candidate_and_enforces_time_cost_byte_cap() {
    let identity = sample_assignment_identity();
    let declarations = vec![OutputDeclarationSpec {
        id: "out-report".into(),
        kind: "verification_report".into(),
        is_workspace_path: false,
    }];
    let sidecar_gen = hex64('1');
    let mut fence =
        ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut eval = EvaluationProvenanceState::new(identity, declarations).unwrap();

    // Pending artifact-only candidate MUST be superseded on exact resume (preserving #744).
    let slot0 = fence.active_provenance.clone();
    let pending_art = eval
        .submit_candidate(
            &fence,
            &slot0,
            &sidecar_gen,
            "cand-art-resume-0",
            &ResultPredecessor::NoHead,
            vec![artifact_output("out-report", "art-1", 1, 'a')],
        )
        .unwrap();
    let resumed_gen = hex64('7');
    let slot0_resumed = fence.resume_active_slot(resumed_gen.clone()).unwrap();
    let superseded = eval.on_exact_resume(&resumed_gen);
    assert_eq!(superseded, vec![pending_art.candidate_digest.clone()]);
    assert_eq!(
        eval.candidates[0].status,
        CandidateStatus::SupersededOnResume {
            superseded_by_launch_generation: resumed_gen,
        }
    );
    assert!(matches!(
        eval.finalize_candidate(&pending_art.candidate_digest, &[], vec![]),
        Err(ProvenanceError::Conflict(_))
    ));
    assert_eq!(eval.current_result_head(), ResultPredecessor::NoHead);

    // Resumed generation submits a fresh candidate; oversized (>512 B) cost evidence fails closed.
    let fresh = eval
        .submit_candidate(
            &fence,
            &slot0_resumed,
            &sidecar_gen,
            "cand-art-resume-1",
            &ResultPredecessor::NoHead,
            vec![artifact_output("out-report", "art-2", 1, 'b')],
        )
        .unwrap();
    let oversized_cost = TimeCostEvidence::Cost {
        cost_micro_usd: 1_000,
        provider_id: "p".repeat(128),
        model_id: "m".repeat(128),
        pricing_snapshot_id: "s".repeat(128),
        usage_record_id: "u".repeat(128),
        usage_digest: hex64('d'),
    };
    let err = eval
        .finalize_candidate(&fresh.candidate_digest, &[], vec![oversized_cost])
        .expect_err("cost record exceeding 512 bytes must fail closed");
    assert!(matches!(err, ProvenanceError::Oversize { limit: 512, .. }));
    assert_eq!(eval.current_result_head(), ResultPredecessor::NoHead);
    assert_eq!(eval.candidates[1].status, CandidateStatus::Pending);
}

#[test]
fn v2_report_url_evidence_reuses_strict_v1_uri_and_utc_timestamp_grammar() {
    let sidecar_gen = hex64('1');
    let fence = ContinuationFence::new("child-slot-0", hex64('2'), sidecar_gen.clone()).unwrap();
    let mut stream = ReportStreamV2State::new(sample_stream_key(), vec!["q1".into()]).unwrap();
    let slot0 = fence.active_provenance.clone();

    let bad_urls = [
        "https:///x",
        "https://host/%GG",
        "https://user:secret@host/",
        "file:///etc/passwd",
    ];
    for (idx, bad_url) in bad_urls.iter().enumerate() {
        let mut draft = sample_report_draft("rep-url", 1, "url check");
        draft.evidence_references = vec![ReportEvidenceReference::Url {
            id: "ref-1".into(),
            url: (*bad_url).into(),
            retrieved_at: "2026-12-16T12:00:00Z".into(),
            excerpt_digest: hex64('b'),
        }];
        let err = stream.submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            &format!("idem-bad-url-{idx}"),
            None,
            &draft,
        );
        assert!(
            matches!(err, Err(ProvenanceError::InvalidInput(_))),
            "expected invalid URL to fail: {bad_url}"
        );
    }

    // Non-UTC offset is also rejected.
    let mut bad_time_draft = sample_report_draft("rep-url", 1, "bad time");
    bad_time_draft.evidence_references = vec![ReportEvidenceReference::Url {
        id: "ref-1".into(),
        url: "https://example.test/spec".into(),
        retrieved_at: "2026-12-16T12:00:00+02:00".into(),
        excerpt_digest: hex64('b'),
    }];
    assert!(matches!(
        stream.submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            "idem-bad-time",
            None,
            &bad_time_draft,
        ),
        Err(ProvenanceError::InvalidInput(_))
    ));

    // Valid URL and UTC timestamp succeed.
    let mut good_draft = sample_report_draft("rep-url", 1, "good url");
    good_draft.evidence_references = vec![ReportEvidenceReference::Url {
        id: "ref-1".into(),
        url: "https://example.test/spec?v=2#section".into(),
        retrieved_at: "2026-12-16T12:00:00Z".into(),
        excerpt_digest: hex64('b'),
    }];
    let good_receipt = stream
        .submit_child_report(
            &fence,
            &slot0,
            &sidecar_gen,
            "idem-good-url",
            None,
            &good_draft,
        )
        .expect("valid URL and UTC timestamp succeed");

    // Deserialized v2 report with recomputed digest but violated body invariants must be rejected
    // by ReportEvidenceSourceV2::from_report (established without evidence, duplicate questionIds).
    let mut unbacked = good_receipt.report.clone();
    unbacked.findings[0].evidence_reference_ids.clear();
    let mut unbacked_val = serde_json::to_value(&unbacked).unwrap();
    unbacked_val
        .as_object_mut()
        .unwrap()
        .remove("contentDigest");
    let (recomputed, _) = domain_digest(RESEARCH_REPORT_V2_DOMAIN, &unbacked_val).unwrap();
    unbacked.content_digest = recomputed;
    assert!(matches!(
        super::report_stream::ReportEvidenceSourceV2::from_report(&sample_stream_key(), &unbacked),
        Err(ProvenanceError::InvalidInput(_))
    ));

    let mut dup_q = good_receipt.report;
    dup_q.question_ids = vec!["q1".into(), "q1".into()];
    let mut dup_val = serde_json::to_value(&dup_q).unwrap();
    dup_val.as_object_mut().unwrap().remove("contentDigest");
    let (recomputed_dup, _) = domain_digest(RESEARCH_REPORT_V2_DOMAIN, &dup_val).unwrap();
    dup_q.content_digest = recomputed_dup;
    assert!(matches!(
        super::report_stream::ReportEvidenceSourceV2::from_report(&sample_stream_key(), &dup_q),
        Err(ProvenanceError::InvalidInput(_))
    ));
}
