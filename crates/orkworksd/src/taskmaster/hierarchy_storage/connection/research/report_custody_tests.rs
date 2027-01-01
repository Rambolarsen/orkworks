use super::*;

#[path = "report_candidate_tests.rs"]
mod candidates;

#[path = "report_citation_tests.rs"]
pub(super) mod citations;

#[path = "report_owner_tests.rs"]
pub(super) mod owners;

fn evidence(source: &Value) -> Row {
    let key = json!({"kind":"assignment-evidence-source","identity":source});
    let mut row = prior("objects", key);
    row.committed = json!({"body":source,"digest":domain("orkworks.assignment-evidence-source.v1",source).unwrap()});
    row
}

// An older report from another run, with no evaluation citing it.
// Reseal source and lookup keys after mutation to isolate the report join.
pub(super) fn historical(alter: impl FnOnce(&mut Value)) -> Example {
    with_target(alter, |_| {})
}

fn with_target(alter: impl FnOnce(&mut Value), alter_report: impl FnOnce(&mut Value)) -> Example {
    with_sources(alter, alter_report, |_, _| None)
}

// Each synthetic proof includes the immutable objects and their outgoing
// edges. The proof does not qualify the producer command or its disposition.
fn with_sources(
    alter: impl FnOnce(&mut Value),
    alter_report: impl FnOnce(&mut Value),
    extend: impl FnOnce(&mut Vec<Row>, &mut Vec<Value>) -> Option<(u64, Row)>,
) -> Example {
    with_effects(alter, alter_report, extend, |_, _| {})
}

fn with_effects(
    alter: impl FnOnce(&mut Value),
    alter_report: impl FnOnce(&mut Value),
    extend: impl FnOnce(&mut Vec<Row>, &mut Vec<Value>) -> Option<(u64, Row)>,
    amend: impl FnOnce(&mut Vec<Row>, &mut BTreeMap<u64, Vec<Value>>),
) -> Example {
    let (prefix, registry) = vectors();
    let mut source = prefix["reportAssumption"]["source"].clone();
    let mut report = registry["registryComponents"]["request"]["report"].clone();
    let mut stream = registry["registryComponents"]["request"]["stream"].clone();
    for v in [&mut source["reportIdentity"], &mut report, &mut stream] {
        v["runId"] = json!(owners::PEER);
    }
    report.as_object_mut().unwrap().remove("contentDigest");
    report["contentDigest"] = json!(domain("orkworks.research-report.v1", &report).unwrap());
    source["contentDigest"] = report["contentDigest"].clone();
    source["sizeBytes"] = json!(canonical(&report).unwrap().len());
    let profile = json!({"stream":stream,"lineage":{"sidecarGeneration":report["sidecarGeneration"],
        "launchGeneration":report["launchGeneration"]},"questionIds":report["questionIds"],"captures":[]});
    let identity = source["reportIdentity"].clone();
    let mut target = prior(
        "objects",
        json!({"kind":"research-report","identity":identity}),
    );
    target.run["runId"] = json!(owners::PEER);
    target.committed = json!({"body":report,"digest":report["contentDigest"]});
    alter(&mut source);
    alter_report(&mut target.committed);
    let consumer = evidence(&source);
    let edge = json!({"consumer":{"key":consumer.key,"digest":consumer.committed["digest"]},
        "target":{"key":target.key,"digest":target.committed["digest"]},"purpose":"evaluation-evidence"});
    let mut rows = origins::other_run();
    rows[0] = target;
    rows.insert(0, consumer);
    let mut edges = vec![edge];
    let mut runs = initial_runs(&rows);
    if let Some(subject) = extend(&mut rows, &mut edges) {
        runs.push(subject);
    }
    let mut effects = BTreeMap::<u64, Vec<Value>>::new();
    let mut heads = Vec::<(Row, Value)>::new();
    for r in rows
        .iter()
        .filter(|r| r.table == "objects" && r.key["kind"] != "research-report")
    {
        let at = source_origin(&r.key, &rows);
        let changes = effects.entry(at).or_default();
        changes.push(insert(
            &json!({"table":"objects","key":r.key,"value":r.committed}),
        ));
        for edge in edges.iter().filter(|edge| edge["consumer"]["key"] == r.key) {
            changes.push(insert(
                &json!({"table":"dependencies","key":edge,"value":{}}),
            ));
        }
        if matches!(
            r.key["kind"].as_str(),
            Some("assignment-result" | "assignment-evaluation")
        ) {
            let mut key = r.key.clone();
            if key["kind"] == "assignment-result" {
                key["identity"] = r.key["identity"]["assignmentIdentity"].clone();
            } else {
                let id = key["identity"].as_object_mut().unwrap();
                id.remove("evaluationRevision");
                id.remove("evaluationDigest");
            }
            let value = json!({"target":{"key":r.key,"digest":r.committed["digest"]}});
            let mut change = insert(&json!({"table":"heads","key":key,"value":value}));
            if let Some(index) = heads.iter().position(|(h, _)| h.key == key) {
                change["beforeDigest"] = heads.remove(index).1;
            }
            heads.push((
                Row {
                    table: "heads",
                    key,
                    run: r.run.clone(),
                    committed: value,
                },
                change["afterDigest"].clone(),
            ));
            changes.push(change);
        }
    }
    rows.extend(heads.into_iter().map(|(head, _)| head));
    amend(&mut rows, &mut effects);
    let mut e = with_writes(rows, runs, effects);
    let view = &e.retained.rows[0].view;
    e.custody = Custody {
        profiles: capture(view, vec![(identity, profile)]),
        forward: capture(view, edges.clone()),
        reverse: capture(view, edges),
    };
    e
}

pub(super) fn with_writes(
    rows: Vec<Row>,
    runs: Vec<(u64, Row)>,
    effects: BTreeMap<u64, Vec<Value>>,
) -> Example {
    let steps = effects.keys().copied().collect::<Vec<_>>();
    let mut e = with_steps(
        rows,
        runs,
        EARLY_START,
        &steps,
        |_, _| {},
        |seq, m| {
            if let Some(at) = effects.get(&seq) {
                m["changes"].as_array_mut().unwrap().extend_from_slice(at);
            }
        },
    );
    for (at, changes) in effects {
        for change in changes {
            if matches!(change["table"].as_str(), Some("objects" | "heads")) {
                e.custody_origins.insert(change["key"].clone(), at);
            }
        }
    }
    e
}

fn source_origin(key: &Value, rows: &[Row]) -> u64 {
    match key["kind"].as_str().unwrap() {
        "assignment-result-candidate" => {
            if rows.iter().any(|row| {
                row.key["kind"] == "assignment-result"
                    && row.committed["body"]["resultRevision"] == 2
                    && row.committed["body"]["candidateDigest"]
                        == key["identity"]["candidateDigest"]
            }) {
                NEXT_CANDIDATE
            } else {
                SUBJECT_CANDIDATE
            }
        }
        "assignment-result" if key["identity"]["resultRevision"] == 1 => SUBJECT_RESULT,
        "assignment-evaluation" if key["identity"]["evaluationRevision"] == 1 => PRIOR,
        "assignment-evidence-source"
            if rows
                .iter()
                .any(|r| r.key["kind"] == "assignment-evaluation") =>
        {
            PRIOR - 1
        }
        _ => H,
    }
}

#[test]
fn publication_cannot_create_or_remove_report_evidence() {
    let (prefix, _) = vectors();
    let source = &prefix["reportAssumption"]["source"];
    let owner = evidence(source);
    let edge = json!({"consumer":{"key":owner.key,"digest":owner.committed["digest"]},
        "target":{"key":{"kind":"research-report","identity":source["reportIdentity"]},
        "digest":source["contentDigest"]},"purpose":"evaluation-evidence"});
    let evaluation = citations::evaluation_ref();
    let assignment = &evaluation["key"]["identity"]["assignmentIdentity"];
    let result = result_row(assignment, None, |_| {});
    let candidate = candidate_row(&result.committed["body"]);
    let mut head = evaluation["key"].clone();
    let stream = head["identity"].as_object_mut().unwrap();
    stream.remove("evaluationDigest");
    stream.remove("evaluationRevision");
    let output_edge = json!({"consumer":evaluation,"target":{"key":{"kind":"assignment-evidence-source",
        "identity":{"sourceKind":"assignment-result-output"}},"digest":"d".repeat(64)},"purpose":"evaluation-evidence"});
    for (table, key) in [
        ("objects", owner.key),
        ("objects", output_edge["target"]["key"].clone()),
        ("dependencies", edge),
        ("objects", candidate.key),
        ("objects", evaluation["key"].clone()),
        ("heads", head),
        ("run_states", prior("objects", Value::Null).run),
        ("root_preparations", prior("objects", Value::Null).run),
        ("parent_attachments", json!("parent-1")),
        ("root_drafts", json!("workspace-1")),
        (
            "quota_usage",
            json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},
                "resource":"preparation-retained-bytes"}),
        ),
        (
            "preparation_artifacts",
            json!({"workspaceId":"workspace-1",
            "runId":source["reportIdentity"]["runId"],"referenceId":"artifact-0"}),
        ),
        ("dependencies", output_edge),
    ] {
        for deletion in [false, true] {
            let e = example(vec![], |m| {
                let mut change = json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":"d".repeat(64)});
                if deletion {
                    change["beforeDigest"] = change["afterDigest"].take();
                }
                let changes = m["changes"].as_array_mut().unwrap();
                changes.push(change);
                changes.sort_by_cached_key(|v| {
                    (v["table"].to_string(), canonical(&v["key"]).unwrap())
                });
            });
            assert!(
                e.read(&mut Budget::new()).is_none(),
                "{table}, deletion {deletion}"
            );
        }
    }
}

#[test]
fn uncited_evidence_still_protects_the_original_report() {
    let e = historical(|_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let (prefix, _) = vectors();
    let dangling = evidence(&prefix["reportAssumption"]["source"]);
    assert!(example(vec![dangling], |_| {})
        .read(&mut Budget::new())
        .is_none());
}

#[test]
fn two_empty_lookups_cannot_hide_uncited_evidence() {
    let mut e = historical(|_| {});
    let view = &e.retained.rows[0].view;
    e.custody.forward = capture(view, vec![]);
    e.custody.reverse = capture(view, vec![]);
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn matching_index_cannot_substitute_report_or_source_bytes() {
    for case in 0..2 {
        let mut e = historical(|_| {});
        let row = e.retained.rows[0]
            .entries
            .iter_mut()
            .find(|row| row.key["kind"] == "assignment-evidence-source")
            .unwrap();
        if case == 0 {
            row.committed["digest"] = json!("a".repeat(64));
        } else {
            row.committed["body"]["contentDigest"] = json!("b".repeat(64));
        }
        let updated = retained_tests::entry(row);
        let entry = e.retained.index[0]
            .entries
            .iter_mut()
            .find(|old| old.table == updated.table && old.key == updated.key)
            .unwrap();
        *entry = updated;
        assert!(e.read(&mut Budget::new()).is_none(), "source {case}");

        // Reseal the direct proof as well to exercise the registry join.
        let e = with_target(
            |_| {},
            |report| {
                if case == 0 {
                    report["digest"] = json!("a".repeat(64));
                } else {
                    report["body"]["reportId"] = json!("other-report");
                }
            },
        );
        assert!(e.read(&mut Budget::new()).is_none(), "report {case}");
    }
}

#[test]
fn both_directions_and_the_source_profile_are_required_at_h() {
    for case in 0..8 {
        let mut e = historical(|_| {});
        let c = &mut e.custody;
        match case {
            0 => c.forward.clear(),
            1 => {
                c.reverse.pop();
            }
            2 => c.profiles.clear(),
            3 => c.forward[0].view.predecessor = e.after.predecessor.clone(),
            4 => c.profiles[0].entries[0].1["stream"]["taskId"] = json!("wrong"),
            5 => c.reverse[0].entries[0]["purpose"] = json!("review-input"),
            6 => {
                for pages in [&mut c.forward, &mut c.reverse] {
                    pages[0].entries[0]["target"]["digest"] = json!("e".repeat(64));
                }
            }
            _ => {
                let edge = c.reverse[0].entries[0].clone();
                c.reverse[0].entries.push(edge);
                c.reverse[1].offset += 1;
            }
        }
        assert!(e.read(&mut Budget::new()).is_none(), "case {case}");
    }
}

#[test]
fn resealed_evidence_must_resolve_the_exact_descriptor() {
    for case in 0..4 {
        let e = historical(|source| match case {
            0 => source["sizeBytes"] = json!(1),
            1 => source["contentDigest"] = json!("e".repeat(64)),
            2 => source["reportIdentity"]["reportVersion"] = json!(2),
            _ => source["reportIdentity"]["workspaceId"] = json!("other"),
        });
        assert!(e.read(&mut Budget::new()).is_none(), "case {case}");
    }
}
