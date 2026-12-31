use super::*;

pub(super) fn evaluation_ref() -> Value {
    cited(|_| {}).custody.forward[0].entries[1]["consumer"].clone()
}

#[test]
fn rating_can_add_a_distinct_output_source() {
    let mut output = None;
    let mut e = cited(|body| {
        let row = evidence(
            &json!({"schemaVersion":1,"sourceKind":"assignment-result-output",
            "assignmentIdentity":body["assignmentIdentity"],"resultRevision":body["resultRevision"],
            "resultDigest":body["resultDigest"],"declarationId":"notes","declarationKind":"text",
            "source":{"kind":"workspace-path","path":"notes.txt"},"sizeBytes":10,"contentDigest":"d".repeat(64)}),
        );
        body["rating"]["evidenceReferences"] = json!([row.committed["digest"]]);
        output = Some(row);
    });
    let row = output.unwrap();
    for pages in [&mut e.custody.forward, &mut e.custody.reverse] {
        for i in [1, 2] {
            let mut edge = pages[0].entries[i].clone();
            edge["target"] = json!({"key":row.key,"digest":row.committed["digest"]});
            append(pages, edge);
        }
    }
    append(&mut e.retained.index, retained_tests::entry(&row));
    append(&mut e.retained.rows, row);
    assert!(e.read(&mut Budget::new()).is_some());
}

#[test]
fn evaluation_owner_and_body_must_match_even_with_reindexed_rows() {
    for owner in [true, false] {
        let mut e = cited(|_| {});
        let (index, row) = e.retained.rows[0]
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, row)| row.key["kind"] == "assignment-evaluation")
            .unwrap();
        if owner {
            row.run["runId"] = json!("other-run");
        } else {
            row.committed["body"]["rating"]["rationale"] = json!("Altered");
        }
        e.retained.index[0].entries[index] = retained_tests::entry(row);
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

pub(super) fn append<T>(pages: &mut [Page<T>], value: T) {
    pages[0].entries.push(value);
    pages[1].offset += 1;
}

pub(super) fn cited(alter: impl FnOnce(&mut Value)) -> Example {
    let mut e = historical(|_| {});
    let source = e.custody.forward[0].entries[0]["consumer"].clone();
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
    let run = &e.retained.rows[0].entries[0].run;
    for field in ["workspaceId", "runId"] {
        body["assignmentIdentity"][field] = run[field].clone();
    }
    let root = body["assignmentIdentity"].clone();
    for outcome in body["criterionOutcomes"].as_array_mut().unwrap() {
        outcome["evidenceReferences"] = json!([source["digest"]]);
    }
    for finding in body["findings"].as_array_mut().unwrap() {
        finding["evidenceReference"] = source["digest"].clone();
    }
    alter(&mut body);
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
        row.committed = json!({"body":body,"digest":digest});
        let edge = json!({"consumer":{"key":row.key,"digest":digest},"target":source,"purpose":"evaluation-evidence"});
        append(&mut e.retained.index, retained_tests::entry(&row));
        append(&mut e.retained.rows, row);
        for pages in [&mut e.custody.forward, &mut e.custody.reverse] {
            append(pages, edge.clone());
        }
        body["predecessor"] =
            json!({"kind":"revision","evaluationRevision":revision,"evaluationDigest":digest});
        body["correctionReason"] = json!("Clarify rationale");
        body["rating"]["rationale"] = json!("No quality assessment yet.");
    }
    let run = e.retained.rows[0].entries[0].run.clone();
    owners::add_seed(
        &mut e,
        &run,
        root["parentSessionId"].as_str().unwrap(),
        &root["bootstrapConfigurationDigest"],
    );
    e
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
