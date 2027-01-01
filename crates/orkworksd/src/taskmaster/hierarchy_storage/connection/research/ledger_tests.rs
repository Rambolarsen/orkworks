use super::{
    domain,
    ledger::RetainedBalance,
    proof_tests::{attach_proof, quota, RESOURCES},
    tests::fixture,
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};

// Bounded membership examples only. The qualified owners still have to
// establish complete command effects and derive totals from retained sources.
pub(super) fn attach_history(row: &mut ResearchPreparation) {
    super::recount_tests::history(row);
    bind_controls(row);
}

pub(super) fn bind_controls(row: &mut ResearchPreparation) {
    super::retained_tests::capture(row);
    bind_balances(row);
}

pub(super) fn bind_balances(row: &mut ResearchPreparation) {
    row.history = Default::default();
    let workspace = json!({"kind":"workspace","workspaceId":row.workspace_id});
    let run = json!({"kind":"run","workspaceId":row.workspace_id,"runId":row.frozen["runId"]});
    let zero =
        |owner: &Value, name: &str| quota(owner.clone(), name, json!({"used":"0","reserved":"0"}));
    let mut init = RESOURCES.map(|n| zero(&workspace, n)).to_vec();
    let mut admission = RESOURCES.map(|n| zero(&run, n)).to_vec();
    let mut balances = vec![];
    for owner in [&workspace, &run] {
        for name in RESOURCES {
            balances.push((zero(owner, name)["key"].clone(), 0, owner == &workspace));
        }
    }
    for (name, pool) in row.retained_usage.as_ref().unwrap().pools() {
        let initial = zero(&workspace, name);
        init.push(initial.clone());
        for (owner, n) in [(&run, pool.run), (&workspace, pool.workspace)] {
            let mut change = quota(
                owner.clone(),
                name,
                json!({"used":n.to_string(),"reserved":"0"}),
            );
            let unchanged = owner == &workspace && n == 0;
            balances.push((change["key"].clone(), n, unchanged));
            if !unchanged {
                if n > 0 {
                    change["beforeDigest"] = if owner == &workspace {
                        initial["afterDigest"].clone()
                    } else {
                        json!("1".repeat(64))
                    };
                }
                admission.push(change);
            }
        }
    }
    for changes in [&mut init, &mut admission] {
        changes.sort_by_cached_key(|v| canonical(&v["key"]).unwrap());
    }
    let first = record(row, 1, "initialize-store", Value::Null, &init);
    let [(table, key, plan), _] = row.approved.rows().unwrap();
    admission.push(super::proof::insertion(table, &key, plan).unwrap());
    let second = record(row, 2, "subject-preparation", first.clone(), &admission);
    row.approved.plan_commit = second.clone();
    for (key, used, initial) in balances {
        let link = if initial { &first } else { &second };
        row.history.retained.insert(
            canonical(&key).unwrap(),
            RetainedBalance {
                used,
                reserved: 0,
                last_commit: link.clone(),
            },
        );
        row.history.rows.push((
            key,
            json!({"used":used.to_string(),"reserved":"0","lastCommit":link}),
        ));
    }
    bind_control_proofs(row, second);
}

pub(super) fn relink_controls(row: &mut ResearchPreparation, names: &[&str], link: &Value) {
    for name in names {
        let c = &mut row.authorization["body"]["intent"]["controls"][*name];
        c["value"]["lastCommit"] = link.clone();
        row.history.control_origins.insert(
            (
                c["table"].as_str().unwrap().to_owned(),
                canonical(&c["key"]).unwrap(),
            ),
            link.clone(),
        );
    }
}

fn version_change(control: &Value, version: u64) -> Value {
    let mut body = control["value"]["body"].clone();
    let task = control["table"] == "research_task_controls";
    let field = if task { "taskVersion" } else { "runVersion" };
    let mut step = |n| {
        body[field] = json!(n);
        if task && n == 1 {
            body["status"] = json!("pending");
            body["reservation"] = Value::Null;
        }
        super::proof::insertion(
            control["table"].as_str().unwrap(),
            &control["key"],
            json!({"schemaVersion":1,"body":body}),
        )
        .unwrap()
    };
    let mut change = step(version);
    change["beforeDigest"] = step(version - 1)["afterDigest"].clone();
    change
}

fn bind_control_proofs(row: &mut ResearchPreparation, mut prev: Value) {
    for (seq, kind, names) in [
        (3, "test-plan", &["plan"][..]),
        (6, "test-allocation", &["launch", "run", "task"][..]),
    ] {
        let mut changes:Vec<_>=names.iter().map(|name|{
            let c=&row.authorization["body"]["intent"]["controls"][*name];
            let digest=domain("orkworks.hierarchy-storage-row.v7",&json!({"table":c["table"],"key":c["key"],"body":{"schemaVersion":1,"body":c["value"]["body"]}})).unwrap();
            json!({"table":c["table"],"key":c["key"],"beforeDigest":"1".repeat(64),"afterDigest":digest})
        }).collect();
        if seq == 3 {
            let [_, (table, key, approval)] = row.approved.rows().unwrap();
            changes.insert(0, super::proof::insertion(table, &key, approval).unwrap());
        }
        if seq == 6 {
            let reservation = super::proof::insertion(
                "research_reservations",
                &row.reservation_key,
                json!({"schemaVersion":1,"body":row.reservation}),
            )
            .unwrap();
            let launch = &row.authorization["body"]["intent"]["controls"]["launch"];
            let key = &launch["key"];
            let mut body = launch["value"]["body"].clone();
            body["allocation"] = Value::Null;
            body["observedDirectories"] = json!([]);
            let mut step = |phase: &str| {
                body["phase"] = json!(phase);
                super::proof::insertion(
                    "research_launch_controls",
                    key,
                    json!({"schemaVersion":1,"body":body}),
                )
                .unwrap()
            };
            let reserved = step("reserved");
            let mut intent = step("allocating");
            intent["beforeDigest"] = reserved["afterDigest"].clone();
            changes[0]["beforeDigest"] = intent["afterDigest"].clone();
            let controls = &row.authorization["body"]["intent"]["controls"];
            let run = &controls["run"];
            let task = &controls["task"];
            row.history.run_before = [4, 5, 6].map(|version| {
                let mut body = run["value"]["body"].clone();
                body["runVersion"] = json!(version);
                body
            });
            let reserve_changes = [
                reserved,
                reservation,
                version_change(run, 5),
                version_change(task, 2),
            ];
            let intent_changes = [intent, version_change(run, 6), version_change(task, 3)];
            changes[1] = version_change(run, 7);
            changes[2] = version_change(task, 4);
            row.reservation_commit = record(row, 4, "test-reservation", prev, &reserve_changes);
            prev = record(
                row,
                5,
                "test-allocation-intent",
                row.reservation_commit.clone(),
                &intent_changes,
            );
            row.history.allocation_intent = prev.clone();
            changes.insert(
                0,
                super::proof::insertion(
                    "research_allocations",
                    &row.allocation_key,
                    json!({"schemaVersion":1,"body":row.allocation}),
                )
                .unwrap(),
            );
        }
        prev = record(row, seq, kind, prev, &changes);
        if seq == 6 {
            row.allocation_commit = prev.clone();
        }
        if seq == 3 {
            row.approved.approval["lastCommit"] = prev.clone();
            row.approved.approval["receipt"]["commit"] = prev.clone();
        }
        relink_controls(row, names, &prev);
    }
    row.commit["commitSequence"] = json!("7");
    bind_predecessor(row, prev);
}

fn record(
    row: &mut ResearchPreparation,
    seq: u64,
    kind: &str,
    previous: Value,
    changes: &[Value],
) -> Value {
    let manifest = json!({"schemaVersion":7,"workspaceId":row.workspace_id,"storageEpoch":row.commit["storageEpoch"],
        "commitSequence":seq.to_string(),"predecessor":previous,"commandKind":kind,"claim":null,"changes":changes});
    let digest = domain("orkworks.hierarchy-storage-change.v7", &manifest).unwrap();
    row.history
        .proofs
        .insert(seq, canonical(&manifest).unwrap());
    json!({"storageEpoch":row.commit["storageEpoch"],"commitSequence":seq.to_string(),"changeDigest":digest})
}

fn accepted(row: &ResearchPreparation) -> bool {
    row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap())
}

#[test]
fn research_bridge_requires_shared_history() {
    let mut row = fixture();
    row.history = Default::default();
    assert!(!accepted(&row));
    for i in 0..18 {
        let mut row = fixture();
        row.history.rows.remove(i);
        assert!(!accepted(&row));
        let mut row = fixture();
        row.history.rows[i] = row.history.rows[(i + 1) % 18].clone();
        assert!(!accepted(&row));
        let mut row = fixture();
        let key = canonical(&row.history.rows[i].0).unwrap();
        row.history.retained.remove(&key);
        assert!(!accepted(&row));
    }
}

#[test]
fn research_bridge_checks_shared_keys_values_and_links() {
    let cases: &[fn(&mut ResearchPreparation)] = &[
        |r| r.history.rows[0].0["owner"]["workspaceId"] = json!("other"),
        |r| r.history.rows[5].0["owner"]["runId"] = json!("other"),
        |r| r.history.rows[4].0["resource"] = json!("other"),
        |r| r.history.rows[0].1["used"] = json!(0),
        |r| r.history.rows[0].1["reserved"] = json!("00"),
        |r| r.history.rows[0].1["used"] = json!("18446744073709551616"),
        |r| r.history.rows[0].1["extra"] = Value::Null,
        |r| r.history.rows[0].1["lastCommit"] = r.commit.clone(),
        |r| r.history.retained.values_mut().next().unwrap().used = 1,
        |r| {
            r.history.proofs.remove(&1);
        },
        |r| r.history.proofs.get_mut(&2).unwrap().push(b' '),
        |r| {
            r.history.proofs.insert(1, r.history.proofs[&2].clone());
        },
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut row = fixture();
        change(&mut row);
        assert!(!accepted(&row), "mutation {i}");
    }
}

// Both scopes have one consumed and one unconsumed receipt slot at H.
pub(super) fn charged() -> ResearchPreparation {
    let mut row = fixture();
    let indices = [8, 3];
    // Anchor both prior balances in the adjacent direct proof. The
    // earlier zero counters precede a gap in the retained history.
    let mut allocation: Value = serde_json::from_slice(&row.history.proofs[&6]).unwrap();
    let mut reserved = vec![];
    let changes = indices.map(|i| {
        let owner = &row.history.rows[i].0["owner"];
        let counters = |used: &str, held: &str| {
            quota(
                owner.clone(),
                RESOURCES[3],
                json!({"used":used,"reserved":held}),
            )
        };
        let mut before = counters("0", "32768");
        before["beforeDigest"] = counters("0", "0")["afterDigest"].clone();
        let mut change = counters("16384", "16384");
        change["beforeDigest"] = before["afterDigest"].clone();
        reserved.push(before);
        change
    });
    allocation["changes"]
        .as_array_mut()
        .unwrap()
        .splice(0..0, reserved);
    rebind_allocation(&mut row, &allocation);
    let prev = row.authorization["body"]["intent"]["expectedCommit"].clone();
    row.commit["commitSequence"] = json!("8");
    let link = record(&mut row, 7, "candidate-admission", prev, &changes);
    for i in indices {
        let (key, value) = &mut row.history.rows[i];
        *value = json!({"used":"16384","reserved":"16384","lastCommit":link});
        row.history.retained.insert(
            canonical(key).unwrap(),
            RetainedBalance {
                used: 16384,
                reserved: 16384,
                last_commit: link.clone(),
            },
        );
    }
    bind_predecessor(&mut row, link);
    super::recount_tests::slots(&mut row);
    row
}

pub(super) fn bind_predecessor(row: &mut ResearchPreparation, link: Value) {
    row.summary_usage.predecessor = link.clone();
    super::recount_tests::rebind(row.inventory.as_mut().unwrap(), link.clone());
    row.authorization["body"]["intent"]["expectedCommit"] = link;
    row.authorization["digest"] = json!(domain(
        "orkworks.research-preparation-authorization.v1",
        &row.authorization["body"]
    )
    .unwrap());
    let h = row.inventory.as_mut().unwrap();
    row.retained_usage.as_mut().unwrap().predecessor = h.view.predecessor.clone();
    for page in &mut h.retained.index {
        page.view = h.view.clone();
    }
    for page in &mut h.retained.rows {
        page.view = h.view.clone();
    }
    attach_proof(row);
}

#[test]
fn research_bridge_checks_original_charged_balances_against_direct_proof() {
    let mut row = charged();
    row.history.rows.reverse();
    assert!(accepted(&row));
    for i in [3, 8] {
        let mut row = charged();
        let (key, value) = &mut row.history.rows[i];
        value["reserved"] = json!("0");
        row.history
            .retained
            .get_mut(&canonical(key).unwrap())
            .unwrap()
            .reserved = 0;
        assert!(!accepted(&row));
    }
}
#[test]
fn research_bridge_checks_shared_resource_ceilings() {
    for (resource, run, workspace) in [
        ("reporting-receipt-bytes", 64, 256),
        ("assignment-record-bytes", 128, 256),
        ("result-payload-bytes", 128, 256),
        ("evaluation-artifact-bytes", 32, 64),
        ("evaluation-artifact-read-bytes", 64, 128),
        ("preparation-retained-bytes", 8, 128),
        ("report-retained-bytes", 32, 256),
        ("child-source-retained-bytes", 8, 64),
        ("child-control-retained-bytes", 8, 64),
    ] {
        for (kind, mib) in [("run", run), ("workspace", workspace)] {
            let key = json!({"owner":{"kind":kind},"resource":resource});
            let limit = mib * 1024 * 1024;
            let mut balance = RetainedBalance {
                used: limit,
                reserved: 0,
                last_commit: Value::Null,
            };
            let value = |n: u64| json!({"used":n.to_string(),"reserved":"0","lastCommit":null});
            assert!(balance.matches(&key, &value(limit)));
            balance.used += 16384;
            assert!(
                !balance.matches(&key, &value(balance.used)),
                "{kind} {resource}"
            );
        }
    }
}

#[test]
fn research_bridge_rejects_relinked_shared_proofs() {
    let cases: &[fn(&mut Value)] = &[
        |m| m["workspaceId"] = json!("other"),
        |m| m["predecessor"]["changeDigest"] = json!("a".repeat(64)),
        |m| m["changes"].as_array_mut().unwrap().swap(0, 1),
        |m| {
            m["changes"].as_array_mut().unwrap().pop();
        },
        |m| m["changes"][1] = m["changes"][0].clone(),
        |m| m["changes"][0]["afterDigest"] = json!("a".repeat(64)),
        |m| m["changes"][0]["beforeDigest"] = Value::Null,
        |m| m["changes"][0]["beforeDigest"] = json!("a".repeat(64)),
    ];
    for (i, modify) in cases.iter().enumerate() {
        let mut row = charged();
        let mut m: Value = serde_json::from_slice(&row.history.proofs[&7]).unwrap();
        modify(&mut m);
        let mut link = row.authorization["body"]["intent"]["expectedCommit"].clone();
        link["changeDigest"] = json!(domain("orkworks.hierarchy-storage-change.v7", &m).unwrap());
        row.history.proofs.insert(7, canonical(&m).unwrap());
        for index in [3, 8] {
            let (key, value) = &mut row.history.rows[index];
            value["lastCommit"] = link.clone();
            row.history
                .retained
                .get_mut(&canonical(key).unwrap())
                .unwrap()
                .last_commit = link.clone();
        }
        bind_predecessor(&mut row, link);
        assert!(!accepted(&row), "mutation {i}");
    }
}

#[test]
fn research_bridge_requires_retained_inventory_even_for_zero_balances() {
    let mut row = fixture();
    row.inventory = None;
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_rejects_resealed_controls_without_original_commitments() {
    // Keep the original byte charge and refresh the matching inventory.
    // Only the original direct control commitment should disagree.
    for (name, path, value) in [
        ("run", "/runVersion", json!(8)),
        ("task", "/taskVersion", json!(5)),
        ("plan", "/planVersion", json!(3)),
        (
            "launch",
            "/observedDirectories/0/object/fileId",
            json!("1903"),
        ),
    ] {
        let mut row = fixture();
        *row.authorization["body"]["intent"]["controls"][name]["value"]["body"]
            .pointer_mut(path)
            .unwrap() = value;
        super::retained_tests::capture(&mut row);
        let predecessor = row.authorization["body"]["intent"]["expectedCommit"].clone();
        bind_predecessor(&mut row, predecessor);
        assert!(!accepted(&row), "{name}");
    }
}

#[test]
fn research_bridge_requires_independent_control_links_and_proofs() {
    for seq in [3, 6] {
        let mut row = fixture();
        row.history.proofs.remove(&seq);
        assert!(!accepted(&row));
    }
    let mut row = fixture();
    row.history.control_origins.pop_first();
    assert!(!accepted(&row));
    let mut row = fixture();
    row.history.control_origins.values_mut().next().unwrap()["changeDigest"] =
        json!("b".repeat(64));
    assert!(!accepted(&row));
    let mut row = charged();
    let mut fork =
        row.authorization["body"]["intent"]["controls"]["run"]["value"]["lastCommit"].clone();
    fork["changeDigest"] = json!("a".repeat(64));
    relink_controls(&mut row, &["run"], &fork);
    let head = row.authorization["body"]["intent"]["expectedCommit"].clone();
    bind_predecessor(&mut row, head);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_checks_rehashed_control_membership() {
    for case in 0..5 {
        let mut row = fixture();
        let plan: Value = serde_json::from_slice(&row.history.proofs[&3]).unwrap();
        let mut m: Value = serde_json::from_slice(&row.history.proofs[&6]).unwrap();
        let changes = m["changes"].as_array_mut().unwrap();
        match case {
            0 => {
                changes.pop();
            }
            1 => changes[1]["key"] = json!({"other":"task"}),
            2 => changes[2]["afterDigest"] = json!("a".repeat(64)),
            3 => changes[3]["afterDigest"] = Value::Null,
            _ => {
                let mut replacement = plan["changes"][1].clone();
                replacement["beforeDigest"] = replacement["afterDigest"].clone();
                replacement["afterDigest"] = json!("a".repeat(64));
                changes.insert(2, replacement);
            }
        }
        rebind_allocation(&mut row, &m);
        assert!(!accepted(&row), "case {case}");
    }
}

#[test]
fn research_bridge_requires_head_but_not_unreferenced_intermediate_proofs() {
    let mut row = fixture();
    let prev = json!({"storageEpoch":row.commit["storageEpoch"],"commitSequence":"7","changeDigest":"a".repeat(64)});
    let other = quota(
        json!({"kind":"run","workspaceId":row.workspace_id,"runId":"other"}),
        RESOURCES[0],
        json!({"used":"0","reserved":"0"}),
    );
    let head = record(&mut row, 8, "test-unrelated", prev, &[other]);
    row.commit["commitSequence"] = json!("9");
    bind_predecessor(&mut row, head);
    assert!(accepted(&row));
    row.history.proofs.remove(&8);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_rejects_rehashed_retained_quota_origins() {
    for i in 10..18 {
        let mut row = fixture();
        super::retained_tests::with_report(&mut row);
        assert!(accepted(&row));
        let target = row.history.rows[i].0.clone();
        let mut manifest: Value = serde_json::from_slice(&row.history.proofs[&2]).unwrap();
        let changes = manifest["changes"].as_array_mut().unwrap();
        let change = changes.iter_mut().find(|c| c["key"] == target).unwrap();
        change["afterDigest"] = json!("a".repeat(64));
        let link = record(
            &mut row,
            2,
            "subject-preparation",
            manifest["predecessor"].clone(),
            manifest["changes"].as_array().unwrap(),
        );
        for (key, value) in &mut row.history.rows {
            if value["lastCommit"]["commitSequence"] == "2" {
                value["lastCommit"] = link.clone();
                row.history
                    .retained
                    .get_mut(&canonical(key).unwrap())
                    .unwrap()
                    .last_commit = link.clone();
            }
        }
        bind_control_proofs(&mut row, link);
        assert!(!accepted(&row), "{target}");
    }
}

#[test]
fn research_bridge_requires_direct_original_source_proofs() {
    for table in ["research_reservations", "research_allocations"] {
        let mut row = fixture();
        row.history.proofs.retain(|_, bytes| {
            let manifest: Value = serde_json::from_slice(bytes).unwrap();
            !manifest["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change["table"] == table)
        });
        assert!(!accepted(&row), "{table}");
    }
}

fn rebind_allocation(row: &mut ResearchPreparation, m: &Value) {
    let link = record(
        row,
        6,
        "test-allocation",
        m["predecessor"].clone(),
        m["changes"].as_array().unwrap(),
    );
    row.allocation_commit = link.clone();
    relink_controls(row, &["launch", "run", "task"], &link);
    bind_predecessor(row, link);
}

#[test]
fn research_bridge_checks_immutable_source_insert_membership_after_rehash() {
    for seq in [4, 6] {
        for case in 0..5 {
            let mut row = fixture();
            let mut m: Value = serde_json::from_slice(&row.history.proofs[&seq]).unwrap();
            let changes = m["changes"].as_array_mut().unwrap();
            let index = usize::from(seq == 4);
            match case {
                0 => {
                    changes.remove(index);
                }
                1 => changes[index]["beforeDigest"] = json!("a".repeat(64)),
                2 => changes[index]["afterDigest"] = json!("a".repeat(64)),
                3 => changes[index]["key"] = json!({"task":"other"}),
                _ => changes.insert(index, changes[index].clone()),
            }
            if seq == 4 {
                let intent = manifest(&row, 5);
                let allocation = manifest(&row, 6);
                rebind_attempt(&mut row, m, intent, allocation, false);
            } else {
                rebind_allocation(&mut row, &m);
            }
            assert!(!accepted(&row), "seq {seq} case {case}");
        }
    }
}

#[test]
fn research_bridge_rejects_earlier_allocation_even_across_a_proof_gap() {
    let mut row = fixture();
    let mut reservation = manifest(&row, 4);
    let intent = manifest(&row, 5);
    let allocation = manifest(&row, 6);
    reservation["changes"]
        .as_array_mut()
        .unwrap()
        .insert(0, allocation["changes"][0].clone());
    rebind_attempt(&mut row, reservation, intent, allocation, true);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_room_for_separate_allocation_intent() {
    let mut row = fixture();
    let reservation: Value =
        serde_json::from_slice(&row.history.proofs.remove(&4).unwrap()).unwrap();
    let mut allocation: Value = serde_json::from_slice(&row.history.proofs[&6]).unwrap();
    let prev = json!({"storageEpoch":row.commit["storageEpoch"],"commitSequence":"4","changeDigest":"a".repeat(64)});
    row.reservation_commit = record(
        &mut row,
        5,
        "test-reservation",
        prev,
        reservation["changes"].as_array().unwrap(),
    );
    allocation["predecessor"] = row.reservation_commit.clone();
    rebind_allocation(&mut row, &allocation);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_checks_source_links_against_the_original_view() {
    for name in ["reservation", "intent", "allocation"] {
        for case in 0..5 {
            let mut row = fixture();
            let link = match name {
                "reservation" => &mut row.reservation_commit,
                "intent" => &mut row.history.allocation_intent,
                _ => &mut row.allocation_commit,
            };
            match case {
                0 => *link = Value::Null,
                1 => link["storageEpoch"] = json!("c".repeat(64)),
                2 => link["changeDigest"] = json!("a".repeat(64)),
                3 => *link = row.commit.clone(),
                _ => link["commitSequence"] = json!("04"),
            }
            assert!(!accepted(&row), "{name} {case}");
        }
    }
}

#[test]
fn research_bridge_requires_durable_allocation_intent_proof() {
    let mut row = fixture();
    row.history.proofs.remove(&5);
    assert!(!accepted(&row));
}

fn manifest(row: &ResearchPreparation, seq: u64) -> Value {
    serde_json::from_slice(&row.history.proofs[&seq]).unwrap()
}

// Rehash every direct proof and the attachment after changing a transition.
// Sparse examples leave unrelated predecessors outside the direct proof set.
fn rebind_attempt(
    row: &mut ResearchPreparation,
    reservation: Value,
    intent: Value,
    allocation: Value,
    sparse: bool,
) {
    let mut prev = reservation["predecessor"].clone();
    for seq in 4..=6 {
        row.history.proofs.remove(&seq);
    }
    let step = if sparse { 2 } else { 1 };
    for (i, (kind, m)) in [
        ("test-reservation", reservation),
        ("test-allocation-intent", intent),
        ("test-allocation", allocation),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = 4 + i as u64 * step;
        if sparse && i > 0 {
            prev = json!({"storageEpoch":row.commit["storageEpoch"],"commitSequence":(seq-1).to_string(),"changeDigest":"9".repeat(64)});
        }
        prev = record(row, seq, kind, prev, m["changes"].as_array().unwrap());
        match i {
            0 => row.reservation_commit = prev.clone(),
            1 => row.history.allocation_intent = prev.clone(),
            _ => row.allocation_commit = prev.clone(),
        }
    }
    relink_controls(row, &["launch", "run", "task"], &prev);
    row.commit["commitSequence"] = json!((5 + 2 * step).to_string());
    bind_predecessor(row, prev);
}

#[test]
fn research_bridge_verifies_allocation_transitions_even_across_unrelated_commits() {
    for sparse in [false, true] {
        for case in 0..9 {
            let mut row = fixture();
            let mut reservation = manifest(&row, 4);
            let mut intent = manifest(&row, 5);
            let mut allocation = manifest(&row, 6);
            let earlier = &mut reservation["changes"][0];
            let middle = &mut intent["changes"][0];
            let later = &mut allocation["changes"][1];
            match case {
                0 => {}
                1 => earlier["beforeDigest"] = json!("a".repeat(64)),
                2 => {
                    earlier["afterDigest"] = json!("b".repeat(64));
                    middle["beforeDigest"] = earlier["afterDigest"].clone();
                }
                3 => {
                    middle["afterDigest"] = json!("c".repeat(64));
                    later["beforeDigest"] = middle["afterDigest"].clone();
                }
                4 => middle["key"]["taskId"] = json!("other"),
                5 => middle["beforeDigest"] = Value::Null,
                6 => later["beforeDigest"] = json!("d".repeat(64)),
                7 => intent["changes"] = json!([]),
                _ => {
                    reservation["changes"].as_array_mut().unwrap().remove(0);
                }
            }
            rebind_attempt(&mut row, reservation, intent, allocation, sparse);
            assert_eq!(accepted(&row), case == 0, "sparse {sparse} case {case}");
        }
    }
}

#[test]
fn research_bridge_allocation_outcome_observations_must_match_source() {
    for i in 0..2 {
        let mut row = fixture();
        let body = &mut row.authorization["body"]["intent"]["controls"]["launch"]["value"]["body"];
        body["observedDirectories"][i]["object"]["fileId"] = json!("9999");
        bind_controls(&mut row);
        assert!(!accepted(&row));
    }
}

#[test]
fn research_bridge_requires_each_allocation_version_update() {
    for table in ["research_run_controls", "research_task_controls"] {
        for seq in 4..=6 {
            let mut row = fixture();
            let mut steps = [manifest(&row, 4), manifest(&row, 5), manifest(&row, 6)];
            steps[seq - 4]["changes"]
                .as_array_mut()
                .unwrap()
                .retain(|c| c["table"] != table);
            let [reserve, intent, outcome] = steps;
            rebind_attempt(&mut row, reserve, intent, outcome, true);
            assert!(!accepted(&row), "{table} at {seq}");
        }
    }
}

#[test]
fn research_bridge_bounds_intervening_run_updates_by_commit_gaps() {
    for (sparse, extra, valid) in [(false, 1, false), (true, 1, true), (true, 2, false)] {
        let mut row = fixture();
        let reservation = manifest(&row, 4);
        let mut intent = manifest(&row, 5);
        let mut outcome = manifest(&row, 6);
        let run = &mut row.authorization["body"]["intent"]["controls"]["run"];
        run["value"]["body"]["runVersion"] = json!(7 + extra);
        row.history.run_before[1]["runVersion"] = json!(5 + extra);
        row.history.run_before[2]["runVersion"] = json!(6 + extra);
        intent["changes"][1] = version_change(run, 6 + extra);
        outcome["changes"][2] = version_change(run, 7 + extra);
        super::retained_tests::capture(&mut row);
        rebind_attempt(&mut row, reservation, intent, outcome, sparse);
        assert_eq!(accepted(&row), valid, "sparse {sparse} extra {extra}");
    }
}

#[test]
fn research_bridge_rejects_rehashed_version_substitutions() {
    for (name, index) in [("run", 1), ("task", 2)] {
        for field in ["beforeDigest", "afterDigest"] {
            let mut row = fixture();
            let reservation = manifest(&row, 4);
            let mut intent = manifest(&row, 5);
            let outcome = manifest(&row, 6);
            let other = version_change(&row.authorization["body"]["intent"]["controls"][name], 9);
            intent["changes"][index][field] = other[field].clone();
            rebind_attempt(&mut row, reservation, intent, outcome, true);
            assert!(!accepted(&row), "{name} {field}");
        }
    }
    for bad in [Value::Null, json!(0), json!(2147483647)] {
        let mut row = fixture();
        row.history.run_before[0]["runVersion"] = bad;
        assert!(!accepted(&row));
    }
}

#[test]
fn research_bridge_requires_original_approval_at_plan_activation() {
    let mut row = fixture();
    row.authorization["body"]["intent"]["controls"]["plan"]["value"]["body"]["latestApproval"]
        ["approvalId"] = json!("forged-approval");
    bind_controls(&mut row);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_checks_exact_original_plan_and_receipt() {
    for (path, other) in [
        ("/body/reviewContextId", json!("a".repeat(64))),
        ("/body/requestDigest", json!("b".repeat(64))),
        ("/body/sidecarGeneration", json!("d".repeat(64))),
        ("/receipt/requestDigest", json!("e".repeat(64))),
        ("/receipt/approvalDigest", json!("a".repeat(64))),
        ("/receipt/approvalId", json!("other--approval")),
        ("/receipt/plan/planRevision", json!(2)),
        ("/receipt/commit/commitSequence", json!("4")),
        ("/lastCommit/changeDigest", json!("e".repeat(64))),
    ] {
        let mut row = fixture();
        *row.approved.approval.pointer_mut(path).unwrap() = other;
        assert!(row.check_approval().is_none(), "{path}");
        assert!(!accepted(&row));
    }
    let mut row = fixture();
    row.approved.plan["scopeText"] = json!("replacement");
    bind_controls(&mut row);
    assert!(!accepted(&row));
    let mut row = fixture();
    row.approved.plan_commit = row.reservation_commit.clone();
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_original_approval_insert_even_after_reapproval() {
    for case in 0..6 {
        let mut row = fixture();
        let mut original = manifest(&row, 3);
        let previous = original["predecessor"].clone();
        let changes = original["changes"].as_array_mut().unwrap();
        match case {
            0 | 5 => {}
            1 => {
                changes.remove(0);
            }
            2 => changes[0]["beforeDigest"] = json!("e".repeat(64)),
            3 => changes[0]["afterDigest"] = json!("a".repeat(64)),
            _ => {
                changes.pop();
            }
        }
        let approved = record(&mut row, 3, "test-plan", previous, changes);
        row.approved.approval["lastCommit"] = approved.clone();
        row.approved.approval["receipt"]["commit"] = approved.clone();
        let mut reservation = manifest(&row, 4);
        reservation["predecessor"] = approved;
        let intent = manifest(&row, 5);
        let outcome = manifest(&row, 6);
        rebind_attempt(&mut row, reservation, intent, outcome, false);
        let plan = &mut row.authorization["body"]["intent"]["controls"]["plan"];
        let mut next = plan["value"]["body"].clone();
        // Four advances cannot fit between reservation 4 and head 7.
        next["planVersion"] = if case == 5 { json!(6) } else { json!(3) };
        next["latestApproval"]["approvalId"] = json!("second-approval");
        next["latestApproval"]["approvalDigest"] = json!("e".repeat(64));
        let change = super::prepared::replace(
            "research_plan_controls",
            &plan["key"],
            json!({"schemaVersion":1,"body":row.approved.activated}),
            json!({"schemaVersion":1,"body":next}),
        )
        .unwrap();
        plan["value"]["body"] = next;
        let prev = row.allocation_commit.clone();
        let latest = record(&mut row, 7, "test-reapproval", prev, &[change]);
        relink_controls(&mut row, &["plan"], &latest);
        row.commit["commitSequence"] = json!("8");
        super::retained_tests::capture(&mut row);
        bind_predecessor(&mut row, latest);
        assert_eq!(accepted(&row), case == 0, "case {case}");
    }
}
