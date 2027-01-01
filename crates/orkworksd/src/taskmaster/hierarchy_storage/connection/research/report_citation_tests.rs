use super::*;

pub(super) fn evaluation_ref() -> Value {
    cited(|_| {}).custody.forward[0].entries[1]["consumer"].clone()
}

pub(in super::super) fn output(body: &Value) -> Row {
    evidence(
        &json!({"schemaVersion":1,"sourceKind":"assignment-result-output",
            "assignmentIdentity":body["assignmentIdentity"],"resultRevision":body["resultRevision"],
            "resultDigest":body["resultDigest"],"declarationId":"notes","declarationKind":"text",
            "source":{"kind":"workspace-path","path":"notes.txt"},"sizeBytes":10,"contentDigest":"d".repeat(64)}),
    )
}

#[test]
fn a_rating_cannot_reference_an_output_without_its_payload() {
    let e = with_output(|body| {
        let row = output(body);
        body["rating"]["evidenceReferences"] = json!([row.committed["digest"]]);
        Some(row)
    });
    assert!(e.read(&mut Budget::new()).is_none());
}

#[path = "report_subject_tests.rs"]
mod subjects;

#[test]
fn an_informational_finding_needs_evidence_but_no_failure() {
    for case in ["ok", "duplicate", "order", "extra", "missing", "too-long"] {
        let e = cited(|body| {
            let reference = body["criterionOutcomes"][0]["evidenceReferences"].clone();
            body["criterionOutcomes"][0]["outcome"] = json!("satisfied");
            body["qualityDimensionOutcomes"][0]["outcome"] = json!("meets");
            body["qualityDimensionOutcomes"][0]["evidenceReferences"] = reference.clone();
            body["rating"]["rating"] = json!(3);
            body["rating"]["evidenceReferences"] = reference;
            let finding = &mut body["findings"][0];
            finding["requiresRework"] = json!(false);
            finding["requiredImpactTargets"] = json!([]);
            finding["description"] = json!("é".repeat(1023));
            finding["location"] = json!("ab");
            let mut second = finding.clone();
            second["id"] = json!("z");
            body["findings"].as_array_mut().unwrap().push(second);
            let findings = &mut body["findings"];
            match case {
                "duplicate" => findings[1]["id"] = findings[0]["id"].clone(),
                "order" => findings.as_array_mut().unwrap().reverse(),
                "extra" => findings[1]["other"] = Value::Null,
                "missing" => findings[1]["evidenceReference"] = Value::Null,
                "too-long" => findings[1]["location"] = json!("abc"),
                _ => (),
            }
        });
        assert_eq!(e.read(&mut Budget::new()).is_some(), case == "ok", "{case}");
    }
}

#[test]
fn a_finding_must_name_a_failing_required_target_in_its_own_review() {
    for case in [
        "valid",
        "criterion",
        "dimension",
        "rating",
        "passed",
        "order",
        "duplicate",
        "extra",
        "missing",
        "informational",
    ] {
        let e = cited(|body| {
            let evidence = &body["criterionOutcomes"][0]["evidenceReferences"][0].clone();
            body["qualityDimensionOutcomes"][0]["outcome"] = json!("below-standard");
            body["qualityDimensionOutcomes"][0]["evidenceReferences"] = json!([evidence]);
            body["rating"]["rating"] = json!(2);
            body["rating"]["evidenceReferences"] = json!([evidence]);
            let targets = &mut body["findings"][0]["requiredImpactTargets"];
            *targets = json!([{"kind":"criterion","id":"C1"},{"kind":"quality-dimension","id":"correctness"},{"kind":"rating"}]);
            match case {
                "criterion" => targets[0]["id"] = json!("other"),
                "dimension" => targets[1]["id"] = json!("other"),
                "rating" => body["rating"]["rating"] = json!(3),
                "passed" => body["criterionOutcomes"][0]["outcome"] = json!("satisfied"),
                "order" => targets.as_array_mut().unwrap().reverse(),
                "duplicate" => targets[1] = targets[0].clone(),
                "extra" => targets[2]["id"] = json!("unexpected"),
                "missing" => *targets = json!([]),
                "informational" => body["findings"][0]["requiresRework"] = json!(false),
                _ => (),
            }
        });
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "valid",
            "{case}"
        );
    }
}

#[test]
fn citing_a_known_source_cannot_supply_a_missing_disputed_review() {
    let e = cited(|body| {
        let key = &body["findings"][0]["evidenceReference"];
        body["findingDisputes"] = json!([{"target":{"reviewerIdentity":{"kind":"user","userReviewId":"absent"},
            "evaluationRevision":1,"findingId":"f-c1"},"evidenceReference":key}]);
    });
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_sealed_outcome_must_be_a_declared_rating_criterion_or_dimension() {
    for case in [
        "rating",
        "criterion",
        "dimension",
        "rationale",
        "finding",
        "field",
    ] {
        let e = cited(|body| match case {
            "rating" => {
                body["rating"]["rating"] = json!(4);
                body["rating"]["evidenceReferences"] =
                    body["criterionOutcomes"][0]["evidenceReferences"].clone();
            }
            "criterion" => body["criterionOutcomes"][0]["outcome"] = json!("unknown"),
            "dimension" => {
                body["qualityDimensionOutcomes"][0]["outcome"] = json!("satisfied");
                body["qualityDimensionOutcomes"][0]["evidenceReferences"] =
                    body["criterionOutcomes"][0]["evidenceReferences"].clone();
            }
            "rationale" => body["rating"]["rationale"] = json!(""),
            "finding" => body["findings"][0]["description"] = json!("é".repeat(1024)),
            "field" => body["criterionOutcomes"][0]["extra"] = Value::Null,
            _ => unreachable!(),
        });
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

fn without_report_citations(output_only: bool, change: impl FnOnce(&mut Value)) -> Example {
    with_sources(
        |_| {},
        |_| {},
        |rows, edges| {
            let subject = add_revisions(rows, edges, |body| {
                change(&mut body["assignmentIdentity"]);
                for outcome in body["criterionOutcomes"].as_array_mut().unwrap() {
                    outcome["outcome"] = json!("unassessed");
                    outcome["evidenceReferences"] = json!([]);
                    outcome["rationale"] = json!("No assessment.");
                }
                body["findings"] = json!([]);
                output_only.then(|| {
                    let row = output(body);
                    body["rating"]["evidenceReferences"] = json!([row.committed["digest"]]);
                    row
                })
            });
            // Keep the uncited report source and any output edges. Drop
            // both revision-to-report links before building either index.
            edges.drain(1..=2);
            Some((SUBJECT_ADMIT, subject))
        },
    )
}

#[test]
fn a_review_without_report_citations_still_needs_the_parent_and_any_referenced_output() {
    let valid = without_report_citations(false, |_| {});
    assert!(valid.read(&mut Budget::new()).is_some());
    let changed = without_report_citations(false, |id| {
        id["parentSessionId"] = json!("wrong-parent");
    });
    assert!(changed.read(&mut Budget::new()).is_none());
    assert!(without_report_citations(true, |_| {})
        .read(&mut Budget::new())
        .is_none());
}

#[test]
fn an_unassessed_root_still_needs_its_original_bootstrap() {
    let valid = without_report_citations(false, |_| {});
    assert!(valid.read(&mut Budget::new()).is_some());
    let changed = without_report_citations(false, |id| {
        id["bootstrapConfigurationDigest"] = json!("0".repeat(64));
    });
    assert!(changed.read(&mut Budget::new()).is_none());
}

#[test]
fn evaluation_owner_and_body_must_match_even_with_reindexed_rows() {
    for owner in [true, false] {
        let mut e = cited(|_| {});
        let row = e.retained.rows[0]
            .entries
            .iter_mut()
            .find(|row| row.key["kind"] == "assignment-evaluation")
            .unwrap();
        if owner {
            row.run["runId"] = json!("other-run");
        } else {
            row.committed["body"]["rating"]["rationale"] = json!("Altered");
        }
        let updated = retained_tests::entry(row);
        let original = e.retained.index[0]
            .entries
            .iter_mut()
            .find(|entry| entry.table == updated.table && entry.key == updated.key)
            .unwrap();
        *original = updated;
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

pub(in super::super) fn cited(alter: impl FnOnce(&mut Value)) -> Example {
    with_output(|body| {
        alter(body);
        None
    })
}

fn with_output(alter: impl FnOnce(&mut Value) -> Option<Row>) -> Example {
    with_sources(
        |_| {},
        |_| {},
        |rows, edges| Some((SUBJECT_ADMIT, add_revisions(rows, edges, alter))),
    )
}

#[test]
fn an_assignment_evaluation_cannot_admit_its_own_subject() {
    for at in [SUBJECT_ADMIT, H] {
        let e = with_sources(
            |_| {},
            |_| {},
            |rows, edges| Some((at, add_revisions(rows, edges, |_| None))),
        );
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), at == SUBJECT_ADMIT);
    }
}

fn add_revisions(
    rows: &mut Vec<Row>,
    edges: &mut Vec<Value>,
    alter: impl FnOnce(&mut Value) -> Option<Row>,
) -> Row {
    revisions(rows, edges, alter, |_| {})
}

fn revisions(
    rows: &mut Vec<Row>,
    edges: &mut Vec<Value>,
    alter: impl FnOnce(&mut Value) -> Option<Row>,
    amend: impl Fn(&mut Value),
) -> Row {
    let source = edges[0]["consumer"].clone();
    let vectors: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/r2-report-vectors.json"
    )))
    .unwrap();
    let parse = |key: &str| {
        serde_json::from_str::<Value>(vectors[key]["canonicalUtf8"].as_str().unwrap()).unwrap()
    };
    let mut body = parse("evaluation");
    let mut identity = parse("evaluationHead");
    // Use the original subject run, separate from both report producers.
    let subject = roots::source(roots::SUBJECT);
    body["assignmentIdentity"] = subject["receipt"]["rootAssignmentIdentity"].clone();
    let summary = roots::example_row("target-admitted", "summary_state", roots::SUBJECT);
    let approved = &summary["checkpoint"]["material"];
    for field in ["criteriaSnapshotDigest", "rubricSnapshotDigest"] {
        body[field] = approved[field].clone();
    }
    body["criterionOutcomes"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    body["criterionOutcomes"][0]["criterionId"] = json!("C1");
    body["qualityDimensionOutcomes"][0]["dimensionId"] = json!("correctness");
    body["findings"].as_array_mut().unwrap().truncate(1);
    body["findings"][0]["requiredImpactTargets"][0]["id"] = json!("C1");
    let mut result = result_row(&body["assignmentIdentity"], None, |_| {});
    body["resultDigest"] = result.committed["digest"].clone();
    let root = &subject["runDefinition"];
    for outcome in body["criterionOutcomes"].as_array_mut().unwrap() {
        outcome["evidenceReferences"] = json!([source["digest"]]);
    }
    for finding in body["findings"].as_array_mut().unwrap() {
        finding["evidenceReference"] = source["digest"].clone();
    }
    let output = alter(&mut body);
    // Owner tests vary the whole assignment. Keep its result self-consistent
    // so those tests still exercise the independent run and bootstrap checks.
    if result.key["identity"]["assignmentIdentity"] != body["assignmentIdentity"] {
        result = result_row(&body["assignmentIdentity"], None, |_| {});
        body["resultDigest"] = result.committed["digest"].clone();
    }
    rows.push(candidate_row(&result.committed["body"]));
    rows.push(result);
    let mut next = body;
    for revision in 1..=2 {
        let mut body = next.clone();
        body["evaluationRevision"] = json!(revision);
        amend(&mut body);
        for field in [
            "assignmentIdentity",
            "resultRevision",
            "resultDigest",
            "reviewerIdentity",
            "evaluationRevision",
        ] {
            identity[field] = body[field].clone();
        }
        let digest = domain("orkworks.assignment-evaluation.v1", &body).unwrap();
        identity["evaluationDigest"] = json!(digest);
        let mut row = prior(
            "objects",
            json!({"kind":"assignment-evaluation","identity":identity}),
        );
        row.run["runId"] = body["assignmentIdentity"]["runId"].clone();
        row.committed = json!({"body":body,"digest":digest});
        let edge = json!({"consumer":{"key":row.key,"digest":digest},"target":source,"purpose":"evaluation-evidence"});
        rows.push(row);
        edges.push(edge);
        next["predecessor"] =
            json!({"kind":"revision","evaluationRevision":revision,"evaluationDigest":digest});
        next["correctionReason"] = json!("Clarify rationale");
        next["rating"]["rationale"] = json!("No quality assessment yet.");
    }
    if let Some(row) = output {
        for i in [1, 2] {
            let mut edge = edges[i].clone();
            edge["target"] = json!({"key":row.key,"digest":row.committed["digest"]});
            edges.push(edge);
        }
        rows.push(row);
    }
    owners::seed(root)
}

#[test]
fn evaluation_heads_need_each_original_transition_even_if_the_final_copies_agree() {
    for case in [
        "valid",
        "absent",
        "wrong-owner",
        "stale",
        "omitted",
        "rewritten",
        "wrong-prior",
    ] {
        let e = with_effects(
            |_| {},
            |_| {},
            |rows, edges| Some((SUBJECT_ADMIT, add_revisions(rows, edges, |_| None))),
            |rows, effects| {
                let old = rows
                    .iter()
                    .find(|r| r.key["identity"]["evaluationRevision"] == 1)
                    .unwrap();
                let earlier = json!({"key":old.key,"digest":old.committed["digest"]});
                let review_head = |table: &str, key: &Value| {
                    table == "heads" && key["kind"] == "assignment-evaluation"
                };
                let head = rows
                    .iter_mut()
                    .find(|r| review_head(r.table, &r.key))
                    .unwrap();
                let at = if matches!(case, "omitted" | "rewritten") {
                    PRIOR
                } else {
                    H
                };
                let writes = effects.get_mut(&at).unwrap();
                let index = writes.iter().position(|c| c["key"] == head.key).unwrap();
                match case {
                    "valid" => (),
                    "absent" => {
                        rows.retain(|r| !review_head(r.table, &r.key));
                        for changes in effects.values_mut() {
                            changes
                                .retain(|c| !review_head(c["table"].as_str().unwrap(), &c["key"]));
                        }
                    }
                    "wrong-owner" => head.run["runId"] = json!(owners::PEER),
                    "stale" => {
                        head.committed["target"] = earlier;
                        let change =
                            insert(&json!({"table":"heads","key":head.key,"value":head.committed}));
                        writes[index]["afterDigest"] = change["afterDigest"].clone();
                    }
                    "omitted" => {
                        writes.remove(index);
                    }
                    "rewritten" => writes[index]["afterDigest"] = json!("f".repeat(64)),
                    "wrong-prior" => writes[index]["beforeDigest"] = json!("f".repeat(64)),
                    _ => unreachable!(),
                }
            },
        );
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "valid",
            "{case}"
        );
    }
}

#[test]
fn resealed_evaluations_require_the_exact_predecessor_and_correction_reason() {
    for case in [
        "no-prior",
        "wrong-digest",
        "empty",
        "over-limit",
        "initial-reason",
        "initial-prior",
    ] {
        let e = with_sources(
            |_| {},
            |_| {},
            |rows, edges| {
                let subject = revisions(
                    rows,
                    edges,
                    |body| {
                        if case == "initial-reason" {
                            body["correctionReason"] = json!("Unexpected");
                        }
                        if case == "initial-prior" {
                            body["predecessor"] = Value::Null;
                        }
                        None
                    },
                    |body| match case {
                        _ if body["evaluationRevision"] != 2 => (),
                        "no-prior" => body["predecessor"] = json!({"kind":"no-head"}),
                        "wrong-digest" => {
                            body["predecessor"]["evaluationDigest"] = json!("d".repeat(64))
                        }
                        "empty" => body["correctionReason"] = json!(""),
                        "over-limit" => body["correctionReason"] = json!("é".repeat(1025)),
                        _ => (),
                    },
                );
                Some((SUBJECT_ADMIT, subject))
            },
        );
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn repeated_citations_need_one_edge_per_revision_in_each_direction() {
    assert!(cited(|_| {}).read(&mut Budget::new()).is_some());
    for missing in [1, 2, 3] {
        let mut e = cited(|_| {});
        for (bit, pages) in [(1, &mut e.custody.forward), (2, &mut e.custody.reverse)] {
            if missing & bit != 0 {
                pages[0].entries.remove(1);
                pages[1].offset -= 1;
            }
        }
        assert!(e.read(&mut Budget::new()).is_none(), "missing {missing}");
    }
}

#[test]
fn both_indexes_agreeing_on_a_substitute_source_is_insufficient() {
    let mut e = cited(|_| {});
    for pages in [&mut e.custody.forward, &mut e.custody.reverse] {
        pages[0].entries[1]["target"]["digest"] = json!("b".repeat(64));
    }
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn resealed_citations_must_resolve_in_every_location() {
    for location in [
        "criterionOutcomes",
        "qualityDimensionOutcomes",
        "rating",
        "findings",
        "duplicate",
    ] {
        let e = cited(|body| {
            let unknown = json!("b".repeat(64));
            match location {
                "rating" => body["rating"]["evidenceReferences"] = json!([unknown]),
                "findings" => body["findings"][0]["evidenceReference"] = unknown,
                "duplicate" => {
                    let refs = &mut body["criterionOutcomes"][0]["evidenceReferences"];
                    *refs = json!([refs[0], refs[0]]);
                }
                _ => body[location][0]["evidenceReferences"] = json!([unknown]),
            }
        });
        assert!(e.read(&mut Budget::new()).is_none(), "{location}");
    }
}
