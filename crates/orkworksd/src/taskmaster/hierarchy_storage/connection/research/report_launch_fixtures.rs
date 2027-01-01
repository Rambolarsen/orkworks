//! Separate proposal, approval, reservation, allocation intent and outcome.
//! Build the transitions from the two published component examples. The
//! strings here identify no executable commands and supply no live authority.
use super::super::super::insert as effect;
use super::*;

pub(super) fn replace(old: &Value, new: &Value) -> Value {
    let mut change = effect(new);
    change["beforeDigest"] = effect(old)["afterDigest"].clone();
    change
}

pub(super) fn charge(resource: &str, before: u64, after: u64, peers: u64) -> [Value; 2] {
    [
        json!({"kind":"run","workspaceId":"workspace-1","runId":format!("{}-1", "a".repeat(64))}),
        json!({"kind":"workspace","workspaceId":"workspace-1"}),
    ]
    .map(|owner| {
        let other = if owner["kind"] == "workspace" {
            peers
        } else {
            0
        };
        let row = |n: u64| {
            json!({"table":"quota_usage",
            "key":{"owner":owner, "resource":resource},
            "value":{"used":(n+other).to_string(),"reserved":"0"}})
        };
        replace(&row(before), &row(after))
    })
}

pub(super) fn steps(prefix: &Value, peer_controls: u64) -> BTreeMap<u64, Vec<Value>> {
    let authorization: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-authorization-components.json"
    )))
    .unwrap();
    let controls = &authorization["authorization"]["body"]["intent"]["controls"];
    let metadata = &prefix["chain"]["metadata"];
    let mut approval = metadata[0].clone();
    approval["value"]["receipt"]
        .as_object_mut()
        .unwrap()
        .remove("commit");
    let mut steps = BTreeMap::new();
    // Independent cumulative byte counts of the four earlier source rows.
    for (at, old, new) in [
        (PLAN, 0, 2016),
        (APPROVE, 2016, 3416),
        (RESERVE, 3416, 4784),
        (ALLOCATE, 4784, 6726),
    ] {
        steps.insert(
            at,
            charge("child-source-retained-bytes", old, new, 0).to_vec(),
        );
    }
    // Sum the key and projected body of each control in the prefix,
    // including the parent runtime, assessment input and lifecycle selector.
    for (at, old, new) in [
        (START, 1578, 2914),
        (PLAN, 2914, 9056),
        (APPROVE, 9056, 9395),
        (RESERVE, 9395, 11700),
        (INTENT, 11700, 11702),
        (ALLOCATE, 11702, 12518),
    ] {
        let peers = if at == START { 0 } else { peer_controls };
        steps.entry(at).or_default().extend(charge(
            "child-control-retained-bytes",
            old,
            new,
            peers,
        ));
    }
    let proposed = &prefix["views"][1]["rows"];
    let initial = &prefix["views"][0]["rows"][0];
    let mut parent = initial.clone();
    parent["value"]["body"]["parentRuntime"] =
        proposed[0]["value"]["body"]["parentRuntime"].clone();
    parent["value"]["body"]["runVersion"] = json!(2);
    steps
        .get_mut(&START)
        .unwrap()
        .push(replace(initial, &parent));
    steps
        .get_mut(&PLAN)
        .unwrap()
        .push(replace(&parent, &proposed[0]));
    let mut run = controls["run"].clone();
    run["value"]["body"]["runVersion"] = json!(4);
    steps.get_mut(&APPROVE).unwrap().extend([
        effect(&approval),
        replace(&proposed[1], &controls["plan"]),
        replace(&proposed[0], &run),
    ]);
    let mut task = proposed[2].clone();
    let mut launch = None;
    for (at, version, phase) in [
        (RESERVE, 2, "reserved"),
        (INTENT, 3, "allocating"),
        (ALLOCATE, 4, "allocated"),
    ] {
        let changes = steps.entry(at).or_default();
        let mut current = controls["launch"].clone();
        let body = &mut current["value"]["body"];
        if at != ALLOCATE {
            body["phase"] = json!(phase);
            body["observedDirectories"] = json!([]);
            body["allocation"] = Value::Null;
        }
        changes.push(match launch {
            None => effect(&current),
            Some(ref old) => replace(old, &current),
        });
        launch = Some(current);
        let mut next = controls["task"].clone();
        next["value"]["body"]["taskVersion"] = json!(version);
        changes.push(replace(&task, &next));
        task = next;
        let mut next = controls["run"].clone();
        next["value"]["body"]["runVersion"] = json!(version + 3);
        changes.push(replace(&run, &next));
        run = next;
    }
    steps.get_mut(&ALLOCATE).unwrap().push(effect(&metadata[2]));
    steps
}

pub(super) fn bind(local: &mut Packet) {
    use crate::taskmaster::hierarchy_storage::connection::research::ledger_tests;
    let p = &mut local.p;
    let approval = drafts::link(&local.proofs[&APPROVE]);
    let allocation = drafts::link(&local.proofs[&ALLOCATE]);
    assert_eq!(p.approved.approval["lastCommit"], approval);
    p.history.allocation_intent = drafts::link(&local.proofs[&INTENT]);
    p.allocation_commit = allocation.clone();
    ledger_tests::relink_controls(p, &["plan"], &approval);
    ledger_tests::relink_controls(p, &["run", "task", "launch"], &allocation);
    ledger_tests::bind_predecessor(p, allocation);
}
