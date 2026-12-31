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
fn rating_can_add_a_distinct_output_source() {
    let e = with_output(|body| {
        let row = output(body);
        body["rating"]["evidenceReferences"] = json!([row.committed["digest"]]);
        Some(row)
    });
    assert!(e.read(&mut Budget::new()).is_some());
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
            Some((6, subject))
        },
    )
}

#[test]
fn an_output_only_evaluation_must_name_the_admitted_parent() {
    let valid = without_report_citations(true, |_| {});
    assert!(valid.read(&mut Budget::new()).is_some());
    let changed = without_report_citations(true, |id| {
        id["parentSessionId"] = json!("wrong-parent");
    });
    assert!(changed.read(&mut Budget::new()).is_none());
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
        |rows, edges| Some((6, add_revisions(rows, edges, alter))),
    )
}

#[test]
fn an_assignment_evaluation_cannot_admit_its_own_subject() {
    for at in [6, 11] {
        let e = with_sources(
            |_| {},
            |_| {},
            |rows, edges| Some((at, add_revisions(rows, edges, |_| None))),
        );
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), at == 6);
    }
}

fn add_revisions(
    rows: &mut Vec<Row>,
    edges: &mut Vec<Value>,
    alter: impl FnOnce(&mut Value) -> Option<Row>,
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
    body["assignmentIdentity"]["workspaceId"] = rows[0].run["workspaceId"].clone();
    let mut root = body["assignmentIdentity"].clone();
    root["goalDigest"] = json!("b".repeat(64));
    root["runDefinitionDigest"] = json!("c".repeat(64));
    for outcome in body["criterionOutcomes"].as_array_mut().unwrap() {
        outcome["evidenceReferences"] = json!([source["digest"]]);
    }
    for finding in body["findings"].as_array_mut().unwrap() {
        finding["evidenceReference"] = source["digest"].clone();
    }
    let output = alter(&mut body);
    identity["assignmentIdentity"] = body["assignmentIdentity"].clone();
    for revision in 1..=2 {
        body["evaluationRevision"] = json!(revision);
        identity["evaluationRevision"] = json!(revision);
        let digest = domain("orkworks.assignment-evaluation.v1", &body).unwrap();
        identity["evaluationDigest"] = json!(digest);
        let mut row = prior(
            "objects",
            json!({"kind":"assignment-evaluation","identity":identity}),
        );
        row.run["runId"] = root["runId"].clone();
        row.committed = json!({"body":body,"digest":digest});
        let edge = json!({"consumer":{"key":row.key,"digest":digest},"target":source,"purpose":"evaluation-evidence"});
        rows.push(row);
        edges.push(edge);
        body["predecessor"] =
            json!({"kind":"revision","evaluationRevision":revision,"evaluationDigest":digest});
        body["correctionReason"] = json!("Clarify rationale");
        body["rating"]["rationale"] = json!("No quality assessment yet.");
    }
    if let Some(row) = output {
        for i in [1, 2] {
            let mut edge = edges[i].clone();
            edge["target"] = json!({"key":row.key,"digest":row.committed["digest"]});
            edges.push(edge);
        }
        rows.push(row);
    }
    owners::seed(&root)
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
        "findingDisputes",
        "duplicate",
    ] {
        let e = cited(|body| {
            let unknown = json!("b".repeat(64));
            match location {
                "rating" => body["rating"]["evidenceReferences"] = json!([unknown]),
                "findings" => body["findings"][0]["evidenceReference"] = unknown,
                "findingDisputes" => {
                    body["findingDisputes"] = json!([{"target":{"reviewerIdentity":body["reviewerIdentity"],"evaluationRevision":1,"findingId":"f-c1"},"evidenceReference":unknown}])
                }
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
