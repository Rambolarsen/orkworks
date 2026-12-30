use super::super::super::input::history::History;
use super::{before, bind, domain, example, json, runtime, Value};
use crate::taskmaster::hierarchy_storage::connection::research::discovery::{Budget, Page, View};

fn pages<T>(view: &View, entries: Vec<T>) -> Vec<Page<T>> {
    let count = entries.len();
    vec![
        Page {
            view: view.clone(),
            offset: 0,
            entries,
        },
        Page {
            view: view.clone(),
            offset: count,
            entries: vec![],
        },
    ]
}

fn sample() -> (Value, View, History) {
    let rows = example();
    let p: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-prefix-components.json"
    )))
    .unwrap();
    let mut later = rows["header"].clone();
    later["commitSequence"] = json!("3");
    later["changeDigest"] = json!("c".repeat(64));
    let view = View {
        workspace: "workspace-1".into(),
        predecessor: later.clone(),
    };
    let mut fresh = rows["inserted"].clone();
    for key in ["inputRevision", "preparationRevision"] {
        fresh["key"][key] = json!(4);
        fresh["value"]["body"][key] = json!(4);
    }
    fresh["value"]["body"]["decision"]["inputRevision"] = json!(4);
    let mut runtimes = p["runtimeHistory"].as_array().unwrap().clone();
    let mut resumed = runtimes[0].clone();
    resumed["key"]["launchGeneration"] = json!("e".repeat(64));
    resumed["value"]["body"]["parent"]["launchGeneration"] =
        resumed["key"]["launchGeneration"].clone();
    resumed["value"]["digest"] = json!(domain(
        "orkworks.research-source-runtime-attachment.v1",
        &resumed["value"]["body"]
    )
    .unwrap());
    resumed["value"]["lastCommit"] = later.clone();
    fresh["value"]["producer"] = runtime(&resumed);
    runtimes.push(resumed);
    fresh["value"]["lastCommit"] = later;
    seal(&mut fresh);
    let mut current = fresh["key"].clone();
    current["inputDigest"] = fresh["value"]["body"]["inputDigest"].clone();
    let report = &p["reportAssumption"]["source"];
    let inputs = pages(
        &view,
        vec![
            rows["assessment"].clone(),
            rows["inserted"].clone(),
            fresh.clone(),
        ],
    );
    let history = History {
        inputs,
        consumers: pages(
            &view,
            vec![
                (report.clone(), fresh["key"].clone()),
                (report.clone(), rows["inserted"]["key"].clone()),
            ],
        ),
        runtimes: pages(&view, runtimes),
        root_assignment: p["context"]["rootAssignmentId"]
            .as_str()
            .unwrap()
            .to_owned(),
        current,
    };
    (rows, view, history)
}

fn seal(row: &mut Value) {
    let body = &mut row["value"]["body"];
    body.as_object_mut().unwrap().remove("inputDigest");
    body["inputDigest"] = json!(domain("orkworks.preparation-input.v1", body).unwrap());
}

fn check(rows: &Value, view: &View, h: &History) -> Option<[Value; 2]> {
    h.verify(
        &bind(&rows["registry"])?,
        &before(rows),
        &rows["updated"],
        view,
        &Default::default(),
        &mut Budget::new(),
    )
}

#[test]
fn later_parent_assessment_preserves_original_effects() {
    let (rows, view, h) = sample();
    assert_eq!(
        check(&rows, &view, &h).unwrap(),
        super::changes(&rows).unwrap()
    );
}

#[test]
fn current_selection_cannot_replace_historical_consumers() {
    let (rows, view, mut h) = sample();
    h.consumers[0].entries.pop();
    h.consumers[1].offset = 1;
    assert!(check(&rows, &view, &h).is_none());
    let (rows, view, mut h) = sample();
    h.inputs[0].entries.remove(0);
    h.inputs[1].offset = 2;
    assert!(check(&rows, &view, &h).is_none());
}

#[test]
fn resealed_history_cannot_substitute_a_different_origin() {
    let (rows, view, mut h) = sample();
    let inserted = &mut h.inputs[0].entries[1];
    inserted["value"]["body"]["decision"]["reasons"][0] = json!("changed");
    seal(inserted);
    assert!(check(&rows, &view, &h).is_none());
    let (rows, view, mut h) = sample();
    h.runtimes[0].entries[0]["value"]["body"]["parent"]["rootAssignmentId"] = json!("other");
    assert!(check(&rows, &view, &h).is_none());
}

#[test]
fn rejects_gaps_aliases_and_drift() {
    let cases: &[fn(&mut History)] = &[
        |h| h.current["inputDigest"] = json!("a".repeat(64)),
        |h| h.inputs[0].entries[2]["value"]["lastCommit"]["commitSequence"] = json!("4"),
        |h| {
            h.inputs[0].entries[0]["value"]["producer"] =
                h.inputs[0].entries[2]["value"]["producer"].clone()
        },
        |h| h.inputs[0].entries[2]["key"]["preparationRevision"] = json!(3),
        |h| h.consumers[0].entries[0].0["contentDigest"] = json!("1".repeat(64)),
        |h| h.consumers[0].entries[1] = h.consumers[0].entries[0].clone(),
        |h| h.runtimes[0].entries[0] = h.runtimes[0].entries[2].clone(),
        |h| h.runtimes[0].entries[1]["value"]["lastCommit"]["storageEpoch"] = json!("a".repeat(64)),
        |h| h.inputs[1].offset = 2,
        |h| {
            h.runtimes.pop();
        },
        |h| h.consumers[1].view.workspace = "other".into(),
    ];
    for (i, alter) in cases.iter().enumerate() {
        let (rows, view, mut h) = sample();
        alter(&mut h);
        assert!(check(&rows, &view, &h).is_none(), "case {i}");
    }
}

#[test]
fn a_child_attachment_cannot_first_appear_in_the_report_commit() {
    let (rows, view, mut h) = sample();
    h.runtimes[0].entries[1]["value"]["lastCommit"] =
        rows["inserted"]["value"]["lastCommit"].clone();
    assert!(check(&rows, &view, &h).is_none());
}

#[test]
fn same_commit_sequence_cannot_name_two_different_changes() {
    let (rows, view, mut h) = sample();
    // The child was already attached at H. Its input came later at C.
    h.runtimes[0].entries[1]["value"]["lastCommit"]["changeDigest"] = json!("a".repeat(64));
    assert!(check(&rows, &view, &h).is_none());
}

#[test]
fn original_publication_also_verifies_before_reassessment() {
    let (rows, mut view, mut h) = sample();
    view.predecessor = rows["inserted"]["value"]["lastCommit"].clone();
    h.current = rows["updated"]["value"]["body"]["currentInput"].clone();
    h.inputs = pages(&view, h.inputs[0].entries[..2].to_vec());
    h.runtimes = pages(&view, h.runtimes[0].entries[..2].to_vec());
    h.consumers = pages(&view, vec![h.consumers[0].entries[1].clone()]);
    assert_eq!(
        check(&rows, &view, &h).unwrap(),
        super::changes(&rows).unwrap()
    );
}

#[test]
fn retained_lookups_share_the_discovery_budget() {
    let (rows, view, h) = sample();
    let mut budget = Budget::new();
    // Eight entries and two probes for each of the three ranges.
    for _ in 0..4096 - 13 {
        budget.observe().unwrap();
    }
    assert!(h
        .verify(
            &bind(&rows["registry"]).unwrap(),
            &before(&rows),
            &rows["updated"],
            &view,
            &Default::default(),
            &mut budget
        )
        .is_none());
}
