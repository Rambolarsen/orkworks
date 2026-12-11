use super::*;
use crate::workflow_observations::{Impact, ObservationKind};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;

fn scope() -> Scope {
    Scope {
        workspace_instance: 7,
        session_id: "internal-session".into(),
        session_created_at: "2026-12-04T15:00:00Z".into(),
        runtime: RuntimeIdentity {
            runtime_instance_id: "internal-runtime".into(),
            run_generation: 2,
        },
        grant_revision: serde_json::from_value(json!(*uuid::Uuid::new_v4().as_bytes())).unwrap(),
        connection_revision: 3,
        selected_provider: "ollama".into(),
        selected_model: Some("synthetic-model".into()),
        selected_effort: None,
    }
}

fn attempt(s: &Scope, generation: u64) -> (PeonDiagnosticAttempt, PeonOutputCaptureIdentity) {
    (
        PeonDiagnosticAttempt {
            generation,
            runtime_identity: s.runtime.clone(),
        },
        PeonOutputCaptureIdentity {
            input_generation: 3,
            min_revision: 4,
            first_revision: 5,
            last_revision: 8,
            runtime_instance_id: s.runtime.runtime_instance_id.clone(),
            run_generation: s.runtime.run_generation,
        },
    )
}

fn provider() -> ProviderObservation {
    ProviderObservation {
        provider_id: "ollama".into(),
        provider_label: "not exported".into(),
        provider_model: Some("synthetic-model".into()),
        provider_state: "healthy".into(),
    }
}

fn candidate() -> PeonWorkflowObservation {
    PeonWorkflowObservation {
        kind: ObservationKind::Obstacle,
        description: "required check failed".into(),
        evidence: "test failed".into(),
        problem_area: Some("required check".into()),
        reported_impact: Impact::Medium,
        confidence: 0.9,
    }
}

fn output<'a>(
    rows: &'a [String],
    candidates: &'a [PeonWorkflowObservation],
    provider: &'a ProviderObservation,
) -> SuccessfulOutput<'a> {
    SuccessfulOutput {
        prepared_rows: rows,
        prompt_sha256: Sha256::digest(crate::peon::build_prompt(rows).as_bytes()).into(),
        candidates,
        provider,
    }
}

fn arm_claim(owner: &CaptureOwner, s: &Scope) -> (CaptureId, Claim) {
    let id = owner.arm_for_tests(s.clone(), 4).unwrap();
    let (a, r) = attempt(s, 5);
    let claim = owner.claim_output(s, id, &a, &r).unwrap();
    (id, claim)
}

#[tokio::test(start_paused = true)]
async fn one_armed_next_attempt_can_publish_exact_packet_and_export_once() {
    let owner = CaptureOwner::default();
    let s = scope();
    let id = owner.arm_for_tests(s.clone(), 4).unwrap();
    assert_eq!(owner.status(&s, id), Ok(Status::Armed));
    assert_eq!(owner.arm_for_tests(s.clone(), 4), Err(Error::Busy));
    let mut other = s.clone();
    other.session_id = "other".into();
    let (a, r) = attempt(&other, 5);
    assert!(matches!(
        owner.claim_output(&other, id, &a, &r),
        Err(Error::NotCurrent)
    ));
    let (a, r) = attempt(&s, 4);
    assert!(matches!(
        owner.claim_output(&s, id, &a, &r),
        Err(Error::NotCurrent)
    ));
    let (a, r) = attempt(&s, 5);
    let claim = owner.claim_output(&s, id, &a, &r).unwrap();
    assert_eq!(owner.status(&s, id), Ok(Status::Claimed));
    assert!(matches!(
        owner.claim_output(&s, id, &a, &r),
        Err(Error::NotCurrent)
    ));
    let rows = vec!["  exact test failed\t".into(), "second row  ".into()];
    let candidates = vec![candidate()];
    let p = provider();
    owner
        .complete_success(&s, &claim, output(&rows, &candidates, &p))
        .unwrap();
    let bytes = owner.preview(&s, id).unwrap();
    assert!(bytes.len() <= MAX_PACKET_BYTES);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schemaVersion"], 1);
    let payload = &value["payload"];
    assert_eq!(payload["preparedRows"], json!(rows));
    assert_eq!(
        payload["parsedCandidates"],
        serde_json::to_value(&candidates).unwrap()
    );
    assert_eq!(
        payload["promptSha256"],
        hex::encode(output(&rows, &candidates, &p).prompt_sha256)
    );
    assert_eq!(payload["attemptGeneration"], 5);
    assert_eq!(payload["firstRevision"], 5);
    let text = std::str::from_utf8(&bytes).unwrap();
    let payload_bytes = text
        .split_once("\"payload\":")
        .unwrap()
        .1
        .strip_suffix('}')
        .unwrap();
    assert_eq!(
        value["payloadSha256"],
        hex::encode(Sha256::digest(payload_bytes.as_bytes()))
    );
    assert!(!text.contains("internal-session"));
    assert!(!text.contains("internal-runtime"));
    assert!(!text.contains("not exported"));
    assert_eq!(owner.consume_for_export(&other, id), Err(Error::NotCurrent));
    assert_eq!(owner.consume_for_export(&s, id).unwrap(), bytes);
    assert_eq!(owner.preview(&s, id), Err(Error::NotCurrent));
    assert_eq!(owner.consume_for_export(&s, id), Err(Error::NotCurrent));
}

#[tokio::test(start_paused = true)]
async fn expiry_consumes_attempt_and_late_result_cannot_restore_it() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    for sequence in 1..150 {
        tokio::time::advance(Duration::from_secs(2)).await;
        owner.renew(&s, id, sequence).unwrap();
    }
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(owner.expire().unwrap());
    assert_eq!(
        owner.status(&s, id),
        Ok(Status::Unavailable(Unavailable::Expired))
    );
    let rows = vec!["test failed".into()];
    assert!(owner
        .complete_success(&s, &claim, output(&rows, &[], &provider()))
        .is_err());
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
    let (new_id, new_claim) = arm_claim(&owner, &s);
    assert_ne!(id, new_id);
    assert!(!owner.revoke(id).unwrap());
    assert!(owner
        .complete_success(&s, &claim, output(&rows, &[], &provider()))
        .is_err());
    owner
        .complete_success(&s, &new_claim, output(&rows, &[], &provider()))
        .unwrap();
    let value: Value = serde_json::from_slice(&owner.preview(&s, new_id).unwrap()).unwrap();
    assert_eq!(value["payload"]["parsedCandidates"], json!([]));
    for sequence in 1..300 {
        tokio::time::advance(Duration::from_secs(2)).await;
        owner.renew(&s, new_id, sequence).unwrap();
    }
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        owner.consume_for_export(&s, new_id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
}

#[tokio::test(start_paused = true)]
async fn revoked_or_changed_identity_cannot_publish_or_export() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    let rows = vec!["test failed".into()];
    let mut changed = s.clone();
    changed.connection_revision += 1;
    assert_eq!(
        owner.complete_success(&changed, &claim, output(&rows, &[], &provider())),
        Err(Error::NotCurrent)
    );
    assert!(owner.revoke(id).unwrap());
    assert!(owner
        .complete_success(&s, &claim, output(&rows, &[], &provider()))
        .is_err());
    let (id, claim) = arm_claim(&owner, &s);
    owner
        .complete_success(&s, &claim, output(&rows, &[], &provider()))
        .unwrap();
    assert_eq!(owner.preview(&changed, id), Err(Error::NotCurrent));
    assert!(owner.revoke(id).unwrap());
    assert_eq!(owner.consume_for_export(&s, id), Err(Error::NotCurrent));
}

#[tokio::test(start_paused = true)]
async fn dispatch_failure_and_unproven_provider_are_not_empty_success() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    owner
        .complete_unavailable(&s, &claim, Unavailable::DispatchUnavailable)
        .unwrap();
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::DispatchUnavailable))
    );
    let (id, claim) = arm_claim(&owner, &s);
    let mut p = provider();
    p.provider_id = "different-provider".into();
    assert_eq!(
        owner.complete_success(&s, &claim, output(&["test failed".into()], &[], &p)),
        Err(Error::Unavailable(Unavailable::InvalidProof))
    );
    assert_eq!(
        owner.status(&s, id),
        Ok(Status::Unavailable(Unavailable::InvalidProof))
    );
}

#[tokio::test(start_paused = true)]
async fn sensitive_or_oversized_content_is_refused_intact() {
    let owner = CaptureOwner::default();
    let s = scope();
    let p = provider();
    for rows in [
        vec!["Password:".into()],
        vec!["Authorization: Bearer example-marker".into()],
        vec!["-----BEGIN PRIVATE KEY-----".into()],
        vec!["hidden\u{1b}[31mtext".into()],
        vec!["pass".into(), "word:".into()],
    ] {
        let (id, claim) = arm_claim(&owner, &s);
        assert_eq!(
            owner.complete_success(&s, &claim, output(&rows, &[], &p)),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
        assert_eq!(
            owner.preview(&s, id),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
    }
    let (id, claim) = arm_claim(&owner, &s);
    let mut c = candidate();
    c.evidence = "api_key=synthetic".into();
    assert_eq!(
        owner.complete_success(&s, &claim, output(&["safe".into()], &[c], &p)),
        Err(Error::Unavailable(Unavailable::Sensitive))
    );
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::Sensitive))
    );
    for rows in [
        vec!["x".repeat(MAX_PACKET_BYTES + 1)],
        vec!["\"".repeat(MAX_PACKET_BYTES / 2)],
    ] {
        let (id, claim) = arm_claim(&owner, &s);
        assert_eq!(
            owner.complete_success(&s, &claim, output(&rows, &[], &p)),
            Err(Error::Unavailable(Unavailable::TooLarge))
        );
        assert_eq!(
            owner.preview(&s, id),
            Err(Error::Unavailable(Unavailable::TooLarge))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn invalid_ranges_and_wrong_attempt_identity_do_not_claim() {
    let owner = CaptureOwner::default();
    let s = scope();
    let id = owner.arm_for_tests(s.clone(), 4).unwrap();
    let (a, mut r) = attempt(&s, 5);
    r.first_revision = r.min_revision;
    assert!(matches!(
        owner.claim_output(&s, id, &a, &r),
        Err(Error::NotCurrent)
    ));
    let (mut a, r) = attempt(&s, 5);
    a.runtime_identity.run_generation += 1;
    assert!(matches!(
        owner.claim_output(&s, id, &a, &r),
        Err(Error::NotCurrent)
    ));
    assert_eq!(owner.status(&s, id), Ok(Status::Armed));
}

#[tokio::test(start_paused = true)]
async fn export_and_revocation_have_one_atomic_winner() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    owner
        .complete_success(
            &s,
            &claim,
            output(&["test failed".into()], &[], &provider()),
        )
        .unwrap();
    let barrier = std::sync::Barrier::new(2);
    let (exported, revoked) = std::thread::scope(|threads| {
        let export = threads.spawn(|| {
            barrier.wait();
            owner.consume_for_export(&s, id).is_ok()
        });
        let revoke = threads.spawn(|| {
            barrier.wait();
            owner.revoke(id).unwrap()
        });
        (export.join().unwrap(), revoke.join().unwrap())
    });
    assert_ne!(exported, revoked);
    assert_eq!(owner.preview(&s, id), Err(Error::NotCurrent));
}

#[tokio::test(start_paused = true)]
async fn mismatched_prompt_digest_or_resolved_model_refuses_packet() {
    let owner = CaptureOwner::default();
    let s = scope();
    let rows = vec!["test failed".into()];
    let p = provider();
    let (id, claim) = arm_claim(&owner, &s);
    let mut wrong_digest = output(&rows, &[], &p);
    wrong_digest.prompt_sha256[0] ^= 1;
    assert_eq!(
        owner.complete_success(&s, &claim, wrong_digest),
        Err(Error::Unavailable(Unavailable::InvalidProof))
    );
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::InvalidProof))
    );

    let (id, claim) = arm_claim(&owner, &s);
    let mut mismatched = provider();
    mismatched.provider_model = Some("another-model".into());
    assert_eq!(
        owner.complete_success(&s, &claim, output(&rows, &[], &mismatched)),
        Err(Error::Unavailable(Unavailable::InvalidProof))
    );
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::InvalidProof))
    );
}

#[tokio::test(start_paused = true)]
async fn all_scope_dimensions_are_required_to_read_or_consume_ready_packet() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    owner
        .complete_success(
            &s,
            &claim,
            output(&["test failed".into()], &[], &provider()),
        )
        .unwrap();
    let mut variants = Vec::new();
    let mut changed = s.clone();
    changed.workspace_instance += 1;
    variants.push(changed);
    let mut changed = s.clone();
    changed.session_created_at = "different".into();
    variants.push(changed);
    let mut changed = s.clone();
    changed.runtime.run_generation += 1;
    variants.push(changed);
    let mut changed = s.clone();
    changed.grant_revision = scope().grant_revision;
    variants.push(changed);
    let mut changed = s.clone();
    changed.selected_model = Some("different".into());
    variants.push(changed);
    let mut changed = s.clone();
    changed.selected_effort = Some("different".into());
    variants.push(changed);
    for variant in variants {
        assert_eq!(owner.preview(&variant, id), Err(Error::NotCurrent));
        assert_eq!(
            owner.consume_for_export(&variant, id),
            Err(Error::NotCurrent)
        );
    }
    assert!(owner.preview(&s, id).is_ok());
}

#[tokio::test(start_paused = true)]
async fn expiry_task_releases_ready_content_without_a_preview_read() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    owner
        .complete_success(
            &s,
            &claim,
            output(&["test failed".into()], &[], &provider()),
        )
        .unwrap();
    tokio::time::advance(Duration::from_secs(8)).await;
    assert!(owner.expire().unwrap());
    assert_eq!(
        owner.status(&s, id),
        Ok(Status::Unavailable(Unavailable::Expired))
    );
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
    assert!(owner.arm_for_tests(s, 5).is_ok());
}

#[tokio::test(start_paused = true)]
async fn credential_env_names_and_quoted_keys_are_refused_in_rows_and_candidates() {
    let owner = CaptureOwner::default();
    let s = scope();
    let p = provider();
    for marker in [
        "ORKWORKS_RENDERER_TOKEN=synthetic-marker",
        "ORKWORKS_OPEN_PLAN_TOKEN=synthetic-marker",
        r#"{"api_key":"synthetic-marker"}"#,
        r#"{"access_token":"synthetic-marker"}"#,
        r#"{"client_secret":"synthetic-marker"}"#,
        r#"{"authorization":"Bearer synthetic-marker"}"#,
    ] {
        let (id, claim) = arm_claim(&owner, &s);
        assert_eq!(
            owner.complete_success(&s, &claim, output(&[marker.into()], &[], &p)),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
        assert_eq!(
            owner.preview(&s, id),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
        let (id, claim) = arm_claim(&owner, &s);
        let mut c = candidate();
        c.evidence = marker.into();
        assert_eq!(
            owner.complete_success(&s, &claim, output(&["safe".into()], &[c], &p)),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
        assert_eq!(
            owner.preview(&s, id),
            Err(Error::Unavailable(Unavailable::Sensitive))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn armed_snapshot_cannot_claim_rearmed_slot_and_revocation_is_runtime_scoped() {
    let owner = CaptureOwner::default();
    let s = scope();
    let old = owner.arm_for_tests(s.clone(), 4).unwrap();
    assert!(owner.armed_for_output("other", 5).unwrap().is_none());
    assert!(owner.armed_for_output(&s.session_id, 4).unwrap().is_none());
    assert_eq!(
        owner.armed_for_output(&s.session_id, 5).unwrap().unwrap().0,
        old
    );
    owner.revoke(old).unwrap();
    let new = owner.arm_for_tests(s.clone(), 4).unwrap();
    let (a, r) = attempt(&s, 5);
    assert!(matches!(
        owner.claim_output(&s, old, &a, &r),
        Err(Error::NotCurrent)
    ));
    let mut wrong_runtime = s.runtime.clone();
    wrong_runtime.run_generation += 1;
    assert!(!owner
        .revoke_session(&s.session_id, Some(&wrong_runtime))
        .unwrap());
    assert_eq!(owner.status(&s, new), Ok(Status::Armed));
    owner.claim_output(&s, new, &a, &r).unwrap();
    owner.revoke_all().unwrap();
    assert_eq!(owner.status(&s, new), Err(Error::NotCurrent));
}

#[tokio::test(start_paused = true)]
async fn reservation_is_inert_revocable_and_never_recreated_by_late_arm() {
    let owner = CaptureOwner::default();
    let s = scope();
    let id = owner.reserve(s.clone()).unwrap();
    assert_eq!(owner.status(&s, id), Ok(Status::Reserved));
    assert_eq!(
        owner
            .armed_for_output(&s.session_id, 5)
            .unwrap()
            .map(|x| x.0),
        None
    );
    assert_eq!(owner.renew(&s, id, 1), Err(Error::NotCurrent));
    assert_eq!(owner.preview(&s, id), Err(Error::NotCurrent));
    assert!(owner.revoke(id).unwrap());
    assert_eq!(owner.arm_reserved(&s, id, 4), Err(Error::NotCurrent));
    let next = owner.reserve(s.clone()).unwrap();
    assert_ne!(next, id);
    let mut changed = s.clone();
    changed.connection_revision += 1;
    assert_eq!(
        owner.arm_reserved(&changed, next, 4),
        Err(Error::NotCurrent)
    );
    assert_eq!(owner.arm_reserved(&s, id, 4), Err(Error::NotCurrent));
    tokio::time::advance(Duration::from_secs(8)).await;
    assert_eq!(owner.arm_reserved(&s, next, 4), Err(Error::NotCurrent));
}

#[tokio::test(start_paused = true)]
async fn lease_renewal_is_single_use_and_cannot_restore_expired_ready_bytes() {
    let owner = CaptureOwner::default();
    let s = scope();
    let id = owner.reserve(s.clone()).unwrap();
    tokio::time::advance(Duration::from_secs(7)).await;
    owner.arm_reserved(&s, id, 4).unwrap();
    // Arm must not extend the reservation's lease.
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(owner.expire().unwrap());
    assert_eq!(owner.renew(&s, id, 1), Err(Error::NotCurrent));

    let id = owner.reserve(s.clone()).unwrap();
    owner.arm_reserved(&s, id, 4).unwrap();
    let (a, r) = attempt(&s, 5);
    let claim = owner.claim_output(&s, id, &a, &r).unwrap();
    owner
        .complete_success(
            &s,
            &claim,
            output(&["test failed".into()], &[], &provider()),
        )
        .unwrap();
    tokio::time::advance(Duration::from_secs(7)).await;
    assert_eq!(owner.renew(&s, id, 2), Err(Error::NotCurrent));
    owner.renew(&s, id, 1).unwrap();
    tokio::time::advance(Duration::from_secs(7)).await;
    assert_eq!(owner.renew(&s, id, 1), Err(Error::NotCurrent));
    assert!(owner.preview(&s, id).is_ok());
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(owner.expire().unwrap());
    assert_eq!(owner.renew(&s, id, 2), Err(Error::NotCurrent));
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
    assert_eq!(
        owner.consume_for_export(&s, id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
}

#[tokio::test(start_paused = true)]
async fn claimed_lease_expiry_rejects_late_completion_even_before_absolute_deadline() {
    let owner = CaptureOwner::default();
    let s = scope();
    let (id, claim) = arm_claim(&owner, &s);
    tokio::time::advance(Duration::from_secs(8)).await;
    assert!(owner
        .complete_success(
            &s,
            &claim,
            output(&["test failed".into()], &[], &provider())
        )
        .is_err());
    assert_eq!(
        owner.status(&s, id),
        Ok(Status::Unavailable(Unavailable::Expired))
    );
    assert_eq!(
        owner.preview(&s, id),
        Err(Error::Unavailable(Unavailable::Expired))
    );
    assert!(owner.armed_for_output(&s.session_id, 6).unwrap().is_none());
}
