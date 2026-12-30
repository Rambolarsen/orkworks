use super::super::tests::fixture;
use super::*;
use serde_json::json;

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

#[path = "report_selection_tests.rs"]
mod selection;

fn sample() -> (View, Consumers) {
    let (prefix, registry) = vectors();
    ranges(&prefix, &registry, 8)
}

fn vectors() -> (Value, Value) {
    let prefix: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-prefix-components.json"
    )))
    .unwrap();
    let registry: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-membership-components.json"
    )))
    .unwrap();
    (prefix, registry)
}

fn ranges(prefix: &Value, registry: &Value, header: u64) -> (View, Consumers) {
    let rows = prefix["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "before-selection")
        .unwrap()["rows"]
        .as_array()
        .unwrap();
    let row = |name: &str| rows.iter().find(|r| r["table"] == name).unwrap().clone();
    let mut view = View {
        workspace: "workspace-1".into(),
        predecessor: prefix["context"]["unqualifiedCommit"].clone(),
    };
    // The ledger fixture extends the example history through preparation at 7.
    view.predecessor["commitSequence"] = json!(header.to_string());
    view.predecessor["changeDigest"] = json!("a".repeat(64));
    let expectation = row("research_expectations");
    let task = expectation["key"].clone();
    let stream = registry["registryComponents"]["request"]["stream"].clone();
    let consumers = Consumers {
        collections: pages(&view, vec![row("research_collections")]),
        expectations: pages(&view, vec![expectation]),
        by_collection: pages(&view, vec![task.clone()]),
        collecting: pages(&view, vec![task.clone()]),
        by_stream: pages(&view, vec![(stream, task)]),
    };
    (view, consumers)
}

#[test]
fn finds_the_single_preselection_pair() {
    let (view, c) = sample();
    let (collection, expectation) = c.local_pair(&fixture(), &view, &mut Budget::new()).unwrap();
    assert_eq!(collection["value"]["body"]["collectionVersion"], 2);
    assert_eq!(expectation["value"]["body"]["expectationVersion"], 2);
}

#[test]
fn includes_noncollecting_tasks_in_both_directions() {
    let (view, mut c) = sample();
    let mut other = c.expectations[0].entries[0].clone();
    other["key"]["taskId"] = json!("previous");
    let task = other["key"].clone();
    let body = &mut other["value"]["body"];
    body["collecting"] = json!(false);
    body["task"] = task.clone();
    body["configuration"]["task"] = task.clone();
    body["scope"]["task"] = task.clone();
    body["reservation"] = Value::Null;
    c.expectations[0].entries.push(other);
    c.expectations[1].offset = 2;
    let p = fixture();
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_none());
    c.by_collection[0].entries.insert(0, task);
    c.by_collection[1].offset = 2;
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_some());
    c.expectations[0].entries[1]["value"]["body"]["collecting"] = json!(true);
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_none());
    c.expectations[0].entries.pop();
    c.expectations[1].offset = 1;
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_none());
}

#[test]
fn denies_mismatched_or_incomplete_lookups() {
    let p = fixture();
    let cases: &[fn(&mut Consumers)] = &[
        |c| c.collections[0].entries[0]["value"]["lastCommit"]["commitSequence"] = json!("9"),
        |c| {
            c.collections[0].entries[0]["value"]["lastCommit"]["storageEpoch"] =
                json!("0".repeat(64))
        },
        |c| c.collections[0].entries[0]["value"]["lastCommit"]["commitSequence"] = json!("8"),
        |c| c.collections[0].entries[0]["value"]["body"]["collectionVersion"] = json!(2147483647),
        |c| c.expectations[0].entries[0]["value"]["body"]["expectationVersion"] = json!(0),
        |c| c.collections[0].entries[0]["value"]["body"]["active"] = json!(false),
        |c| c.expectations[0].entries[0]["value"]["body"]["selectedReport"] = json!({}),
        |c| {
            c.expectations[0].entries[0]["value"]["body"]["scope"]["scopeDigest"] =
                json!("f".repeat(64))
        },
        |c| c.expectations[0].entries[0]["value"]["body"]["reservation"] = Value::Null,
        |c| c.expectations[0].entries[0]["value"]["body"]["collecting"] = json!(false),
        |c| c.by_stream[0].entries[0].0["childSessionId"] = json!("other"),
        |c| c.by_stream[0].entries[0].1["planRevision"] = json!(2),
        |c| c.by_collection[0].entries[0]["taskId"] = json!("other"),
        |c| c.collecting[0].entries[0]["workspaceId"] = json!("foreign"),
        |c| c.collecting[1].view.predecessor["commitSequence"] = json!("2"),
        |c| c.by_stream[1].offset = 0,
        |c| {
            c.by_collection.pop();
        },
        |c| {
            let duplicate = c.expectations[0].entries[0].clone();
            c.expectations[0].entries.push(duplicate);
            c.expectations[1].offset = 2;
        },
        |c| {
            let duplicate = c.by_stream[0].entries[0].clone();
            c.by_stream[0].entries.push(duplicate);
            c.by_stream[1].offset = 2;
        },
    ];
    for (i, mutate) in cases.iter().enumerate() {
        let (view, mut c) = sample();
        mutate(&mut c);
        assert!(
            c.local_pair(&p, &view, &mut Budget::new()).is_none(),
            "case {i}"
        );
    }
}

#[test]
fn shares_discovery_budget_through_the_last_probe() {
    let (view, c) = sample();
    let p = fixture();
    let mut budget = Budget::new();
    // Five ranges each cost one page, one occurrence and an end probe.
    for _ in 0..4096 - 15 {
        budget.observe().unwrap();
    }
    assert!(c.local_pair(&p, &view, &mut budget).is_some());
    assert!(budget.observe().is_none());
    let mut short = Budget::new();
    for _ in 0..4096 - 14 {
        short.observe().unwrap();
    }
    assert!(c.local_pair(&p, &view, &mut short).is_none());
    let mut bytes = Budget::new();
    bytes.charge(16 * 1024 * 1024 - 1).unwrap();
    assert!(c.local_pair(&p, &view, &mut bytes).is_none());
}

#[test]
fn charges_both_owned_lookup_keys_before_allocating_them() {
    let (view, c) = sample();
    let p = fixture();
    let task_size = canonical(&c.by_collection[0].entries[0]).unwrap().len();
    let total = canonical(&c.collections[0].entries[0]).unwrap().len()
        +canonical(&c.expectations[0].entries[0]).unwrap().len()
        +serde_json::to_vec(&c.by_stream[0].entries[0]).unwrap().len()
        // By-collection and collecting reads, plus the two lookup copies.
        +4*task_size;
    for shortage in [0, 1] {
        let mut budget = Budget::new();
        budget.charge(16 * 1024 * 1024 - total + shortage).unwrap();
        assert_eq!(
            c.local_pair(&p, &view, &mut budget).is_some(),
            shortage == 0
        );
    }
}

#[test]
fn denies_substitution_of_original_reservation() {
    let (view, c) = sample();
    let mut p = fixture();
    p.commit["commitSequence"] = json!("9");
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_none());
    let mut p = fixture();
    p.reservation["childSessionId"] = json!("other");
    assert!(c.local_pair(&p, &view, &mut Budget::new()).is_none());
}
