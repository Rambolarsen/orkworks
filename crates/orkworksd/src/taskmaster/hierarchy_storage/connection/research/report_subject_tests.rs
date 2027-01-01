//! Change the subject or reviewer while preserving the evaluation's own proofs.
use super::*;

#[test]
fn matching_evaluation_and_dependency_proofs_cannot_replace_the_subject_result() {
    let e = with_sources(
        |_| {},
        |_| {},
        |rows, edges| {
            let run = add_revisions(rows, edges, |_| None);
            rows.retain(|row| {
                !matches!(
                    row.key["kind"].as_str(),
                    Some("assignment-result" | "assignment-result-candidate")
                )
            });
            Some((SUBJECT_ADMIT, run))
        },
    );
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn an_evaluation_must_match_both_the_revision_and_the_digest() {
    for field in ["resultRevision", "resultDigest"] {
        let e = cited(|body| {
            body[field] = if field == "resultRevision" {
                json!(2)
            } else {
                json!("d".repeat(64))
            };
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{field}");
    }
}

#[test]
fn a_correction_keeps_its_exact_subject_even_when_the_result_head_moves() {
    for second in [false, true] {
        for at in [PRIOR - 1, PRIOR, H] {
            let e = with_effects(
                |_| {},
                |_| {},
                |rows, edges| {
                    let id = &roots::source(roots::SUBJECT)["receipt"]["rootAssignmentIdentity"];
                    let first = result_row(id, None, |_| {});
                    let next = result_row(id, Some(&first), |_| {});
                    let run = add_revisions(rows, edges, |body| {
                        if second {
                            body["resultRevision"] = json!(2);
                            body["resultDigest"] = next.committed["digest"].clone();
                        }
                        None
                    });
                    rows.push(candidate_row(&next.committed["body"]));
                    rows.push(next);
                    Some((SUBJECT_ADMIT, run))
                },
                |_, effects| {
                    let last = effects.get_mut(&H).unwrap();
                    let mut moved = Vec::new();
                    last.retain(|change| {
                        if change["key"]["kind"] != "assignment-result" {
                            return true;
                        }
                        moved.push(change.clone());
                        false
                    });
                    assert_eq!(moved.len(), 2);
                    effects.entry(at).or_default().extend(moved);
                },
            );
            assert!(e.local.verify().is_some());
            // The first evaluation is at PRIOR. An earlier result remains
            // available by its original key, even after a new head at H.
            assert_eq!(
                e.read(&mut Budget::new()).is_some(),
                !second || at < PRIOR,
                "review second={second}, inserted at {at}"
            );
        }
    }
}

#[test]
fn a_user_review_cannot_use_a_child_reporter_or_an_unbacked_artifact() {
    for case in ["child", "extra", "artifact"] {
        let e = cited(|body| match case {
            "child" => {
                body["reporterSource"] = json!({"kind":"child","authorityGeneration":{
                "kind":"child-launch","generation":"1".repeat(64),"sidecarGeneration":"2".repeat(64)}})
            }
            "extra" => body["reporterSource"]["authorityGeneration"] = Value::Null,
            "artifact" => {
                body["reviewedEvaluationRef"] = evaluation_ref()["key"]["identity"].clone()
            }
            _ => unreachable!(),
        });
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn a_child_review_requires_more_than_a_claimed_reviewer_assignment() {
    let e = cited(|body| {
        let (prefix, _) = vectors();
        body["reviewerIdentity"] = json!({"kind":"child",
            "assignmentIdentity":prefix["chain"]["assignment"]["assignmentIdentity"]});
        body["reporterSource"] = json!({"kind":"child","authorityGeneration":{
            "kind":"child-launch","generation":"1".repeat(64),"sidecarGeneration":"2".repeat(64)}});
    });
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_second_user_stream_needs_the_first_streams_invalidation() {
    let e = with_sources(
        |_| {},
        |_| {},
        |rows, edges| {
            let run = revisions(
                rows,
                edges,
                |_| None,
                |body| {
                    if body["evaluationRevision"] != 2 {
                        return;
                    }
                    body["reviewerIdentity"]["userReviewId"] = json!("replacement");
                    body["evaluationRevision"] = json!(1);
                    body["predecessor"] = json!({"kind":"no-head"});
                    body["correctionReason"] = Value::Null;
                },
            );
            Some((SUBJECT_ADMIT, run))
        },
    );
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn an_earlier_review_and_its_correction_both_use_the_approved_context() {
    for field in [
        "criteriaSnapshotDigest",
        "rubricSnapshotDigest",
        "criterion",
        "dimension",
        "missing",
    ] {
        for revision in 1..=2 {
            let e = with_sources(
                |_| {},
                |_| {},
                |rows, edges| {
                    let run = revisions(
                        rows,
                        edges,
                        |_| None,
                        |body| {
                            if body["evaluationRevision"] != revision {
                                return;
                            }
                            match field {
                                "criterion" => {
                                    body["criterionOutcomes"][0]["criterionId"] = json!("other");
                                    body["findings"][0]["requiredImpactTargets"][0]["id"] =
                                        json!("other");
                                }
                                "dimension" => {
                                    body["qualityDimensionOutcomes"][0]["dimensionId"] =
                                        json!("other")
                                }
                                "missing" => body["qualityDimensionOutcomes"] = json!([]),
                                _ => body[field] = json!("a".repeat(64)),
                            }
                        },
                    );
                    Some((SUBJECT_ADMIT, run))
                },
            );
            assert!(
                e.read(&mut Budget::new()).is_none(),
                "{field} revision {revision}"
            );
        }
    }
}
