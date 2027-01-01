//! Reconstruct the two intervening control views backwards from the
//! independent published prefix, including the original session revision.
use super::*;

pub(super) const TABLES: [&str; 4] = [
    "research_plan_controls",
    "research_task_controls",
    "research_launch_controls",
    "research_session_states",
];

const CONTROL: &str = "child-control-retained-bytes";

pub(super) fn rows(prefix: &Value) -> [(&'static str, Value); 4] {
    let rows = &prefix["views"][2]["rows"];
    std::array::from_fn(|i| {
        let row = &rows[i + 1];
        assert_eq!(row["table"], TABLES[i]);
        (TABLES[i], row.clone())
    })
}

pub(super) fn steps(prefix: &Value, peers: u64, child: u64) -> BTreeMap<u64, Vec<Value>> {
    let started = &prefix["views"][2]["rows"];
    let mut pending = started.clone();
    pending[0]["value"]["body"]["runVersion"] = json!(9);
    pending[2]["value"]["body"]["taskVersion"] = json!(6);
    pending[2]["value"]["body"]["status"] = json!("launching");
    pending[3]["value"]["body"]["phase"] = json!("spawn-pending");
    let state = &mut pending[4]["value"]["body"];
    state["state"] = json!("prepared");
    state["producerRevision"] = json!("1");
    state["runtime"] = Value::Null;

    let mut prepared = pending.clone();
    prepared[0]["value"]["body"]["runVersion"] = json!(8);
    prepared[2]["value"]["body"]["taskVersion"] = json!(5);
    prepared[3]["value"]["body"]["phase"] = json!("prepared");
    prepared[3]["value"]["body"]["spawnRuntime"] = Value::Null;

    // Sum of canonical keys and bodies in the control prefix, plus
    // the lifecycle selector. Success includes 1116 runtime bytes.
    let mut intent = launch::charge(CONTROL, 13810, 13985, peers).to_vec();
    let mut success = launch::charge(CONTROL, 13985, 15500, peers).to_vec();
    for i in [0, 2, 3] {
        intent.push(launch::replace(&prepared[i], &pending[i]));
        success.push(launch::replace(&pending[i], &started[i]));
    }
    success.push(launch::replace(&pending[4], &started[4]));
    BTreeMap::from([(SPAWN_INTENT, intent), (child, success)])
}
