//! Candidate and result copies are sealed separately. Both physical keys,
//! original proofs and retained indexes follow each changed copy.
use super::*;

fn seal(candidate: &mut Row, result: &mut Row, hash: &str) {
    candidate.key["identity"]["candidateDigest"] = json!(hash);
    candidate.committed["digest"] = json!(hash);
    result.committed["body"]["candidateDigest"] = json!(hash);
    let digest = domain("orkworks.assignment-result.v1", &result.committed["body"]).unwrap();
    result.committed["digest"] = json!(digest);
    result.key["identity"]["resultDigest"] = json!(digest);
}

fn history(
    change: impl FnOnce(&mut Vec<Row>),
    order: impl FnOnce(&mut BTreeMap<u64, Vec<Value>>),
) -> Example {
    with_effects(
        |_| {},
        |_| {},
        |rows, _| {
            let assignment = &roots::source(owners::PEER)["receipt"]["rootAssignmentIdentity"];
            let result = result_row(assignment, None, |_| {});
            let mut pair = vec![candidate_row(&result.committed["body"]), result];
            change(&mut pair);
            rows.extend(pair);
            None
        },
        |_, effects| order(effects),
    )
}

#[test]
fn a_resealed_proposal_must_match_the_result_even_when_all_digests_agree() {
    for case in [
        "valid",
        "generation",
        "sidecar",
        "outputs",
        "predecessor",
        "extra",
        "schema",
        "key",
        "digest",
        "invented",
        "run",
        "assignment",
    ] {
        let e = history(
            |pair| {
                let [candidate, result] = pair.as_mut_slice() else {
                    unreachable!()
                };
                let body = &mut candidate.committed["body"];
                match case {
                    "generation" => {
                        body["authorityGeneration"]["generation"] = json!("4".repeat(64))
                    }
                    "sidecar" => {
                        body["authorityGeneration"]["sidecarGeneration"] = json!("4".repeat(64))
                    }
                    "outputs" => {
                        body["outputs"] = json!([{"declarationId":"notes","declarationKind":"text","state":"missing"}])
                    }
                    "predecessor" => {
                        body["predecessor"] = json!({"kind":"revision","resultRevision":1,"resultDigest":"a".repeat(64)})
                    }
                    "extra" => body["timeCostEvidence"] = json!([]),
                    "schema" => body["schemaVersion"] = json!(2),
                    "assignment" => {
                        body["assignmentIdentity"]["rootAssignmentId"] = json!("other");
                        candidate.key["identity"]["assignmentIdentity"] =
                            body["assignmentIdentity"].clone();
                    }
                    "run" => candidate.run["runId"] = json!("other"),
                    _ => (),
                }
                let hash = if case == "invented" {
                    "6".repeat(64)
                } else {
                    domain("orkworks.assignment-result-candidate.v1", body).unwrap()
                };
                seal(candidate, result, &hash);
                if case == "key" {
                    candidate.key["identity"]["extra"] = Value::Null;
                }
                if case == "digest" {
                    candidate.committed["digest"] = json!("5".repeat(64));
                }
            },
            |_| {},
        );
        assert!(e.local.verify().is_some(), "{case}");
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "valid",
            "{case}"
        );
    }
}

#[test]
fn every_retained_candidate_needs_one_result_in_this_projection() {
    for case in ["valid", "absent", "orphan", "extra"] {
        let e = history(
            |pair| match case {
                "absent" => {
                    pair.remove(0);
                }
                "orphan" => {
                    pair.pop();
                }
                "extra" => {
                    let mut body = pair[0].committed["body"].clone();
                    body["authorityGeneration"]["generation"] = json!("5".repeat(64));
                    pair.push(candidate_row(&body));
                }
                _ => (),
            },
            |_| {},
        );
        assert!(e.local.verify().is_some(), "{case}");
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "valid",
            "{case}"
        );
    }
}

#[test]
fn candidate_insertion_must_follow_admission_and_precede_its_result() {
    for at in [PEER_ADMIT, SUBJECT_CANDIDATE, SUBJECT_RESULT, H] {
        let e = history(
            |_| {},
            |effects| {
                let changes = effects.remove(&SUBJECT_CANDIDATE).unwrap();
                effects.entry(at).or_default().extend(changes);
            },
        );
        assert!(e.local.verify().is_some());
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            at == SUBJECT_CANDIDATE,
            "at {at}"
        );
    }
}

#[test]
fn a_second_candidate_needs_a_new_generation_and_the_committed_predecessor() {
    for case in [
        "valid",
        "same-generation",
        "too-early",
        "same-commit",
        "at-result",
    ] {
        let e = history(
            |pair| {
                let first = &pair[1];
                let next = result_row(
                    &first.committed["body"]["assignmentIdentity"],
                    Some(first),
                    |body| {
                        if case == "same-generation" {
                            body["authorityGeneration"] =
                                first.committed["body"]["authorityGeneration"].clone();
                        }
                    },
                );
                pair.push(candidate_row(&next.committed["body"]));
                pair.push(next);
            },
            |effects| {
                let at = match case {
                    "too-early" => SUBJECT_CANDIDATE,
                    "same-commit" => SUBJECT_RESULT,
                    "at-result" => H,
                    _ => NEXT_CANDIDATE,
                };
                let changes = effects.remove(&NEXT_CANDIDATE).unwrap();
                effects.entry(at).or_default().extend(changes);
            },
        );
        assert!(e.local.verify().is_some(), "{case}");
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "valid",
            "{case}"
        );
    }
}
