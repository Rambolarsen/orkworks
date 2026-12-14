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
    let workspace = json!({"kind":"workspace","workspaceId":row.workspace_id});
    let run = json!({"kind":"run","workspaceId":row.workspace_id,"runId":row.frozen["runId"]});
    let mut previous = Value::Null;
    for (index, (kind, owner)) in [
        ("initialize-store", workspace),
        ("subject-preparation", run),
    ]
    .into_iter()
    .enumerate()
    {
        let changes =
            RESOURCES.map(|name| quota(owner.clone(), name, json!({"used":"0","reserved":"0"})));
        previous = record(row, index as u64 + 1, kind, previous, &changes);
        for change in changes {
            let key = change["key"].clone();
            row.history.retained.insert(
                canonical(&key).unwrap(),
                RetainedBalance {
                    used: 0,
                    reserved: 0,
                    last_commit: previous.clone(),
                },
            );
            row.history.rows.push((
                key,
                json!({"used":"0","reserved":"0","lastCommit":previous}),
            ));
        }
    }
    bind_controls(row);
}

fn relink_controls(row: &mut ResearchPreparation, names: &[&str], link: &Value) {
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

pub(super) fn bind_controls(row: &mut ResearchPreparation) {
    let mut prev = row.history.rows[8].1["lastCommit"].clone();
    for (seq, kind, names) in [
        (3, "test-plan", &["plan"][..]),
        (4, "test-allocation", &["launch", "run", "task"][..]),
    ] {
        let changes:Vec<_>=names.iter().map(|name|{
            let c=&row.authorization["body"]["intent"]["controls"][*name];
            let digest=domain("orkworks.hierarchy-storage-row.v7",&json!({"table":c["table"],"key":c["key"],"body":{"schemaVersion":1,"body":c["value"]["body"]}})).unwrap();
            json!({"table":c["table"],"key":c["key"],"beforeDigest":"1".repeat(64),"afterDigest":digest})
        }).collect();
        prev = record(row, seq, kind, prev, &changes);
        relink_controls(row, names, &prev);
    }
    row.commit["commitSequence"] = json!("5");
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
    for i in 0..10 {
        let mut row = fixture();
        row.history.rows.remove(i);
        assert!(!accepted(&row));
        let mut row = fixture();
        row.history.rows[i] = row.history.rows[(i + 1) % 10].clone();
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
    let changes = indices.map(|i| {
        let owner = &row.history.rows[i].0["owner"];
        let mut change = quota(
            owner.clone(),
            RESOURCES[3],
            json!({"used":"16384","reserved":"16384"}),
        );
        change["beforeDigest"] = quota(
            owner.clone(),
            RESOURCES[3],
            json!({"used":"0","reserved":"0"}),
        )["afterDigest"]
            .clone();
        change
    });
    let prev = row.authorization["body"]["intent"]["expectedCommit"].clone();
    row.commit["commitSequence"] = json!("6");
    let link = record(&mut row, 5, "candidate-admission", prev, &changes);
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

fn bind_predecessor(row: &mut ResearchPreparation, link: Value) {
    use super::accounting::{Pool, RetainedUsage};
    row.retained_usage = Some(RetainedUsage {
        predecessor: link.clone(),
        source: Pool {
            run: 65536,
            workspace: 131072,
        },
        control: Pool {
            run: 32768,
            workspace: 98304,
        },
        other_run_bytes: 8192,
    });
    row.summary_usage.predecessor = link.clone();
    super::recount_tests::rebind(row.inventory.as_mut().unwrap(), link.clone());
    row.authorization["body"]["intent"]["expectedCommit"] = link;
    row.authorization["digest"] = json!(domain(
        "orkworks.research-preparation-authorization.v1",
        &row.authorization["body"]
    )
    .unwrap());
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
        let mut m: Value = serde_json::from_slice(&row.history.proofs[&5]).unwrap();
        modify(&mut m);
        let mut link = row.authorization["body"]["intent"]["expectedCommit"].clone();
        link["changeDigest"] = json!(domain("orkworks.hierarchy-storage-change.v7", &m).unwrap());
        row.history.proofs.insert(5, canonical(&m).unwrap());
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
    for (name, field, value) in [
        ("run", "runVersion", json!(29)),
        ("task", "taskVersion", json!(28)),
        ("plan", "planVersion", json!(18)),
        ("launch", "observedDirectories", json!([])),
    ] {
        let mut row = fixture();
        row.authorization["body"]["intent"]["controls"][name]["value"]["body"][field] = value;
        let predecessor = row.authorization["body"]["intent"]["expectedCommit"].clone();
        bind_predecessor(&mut row, predecessor);
        assert!(!accepted(&row), "{name}");
    }
}

#[test]
fn research_bridge_requires_independent_control_links_and_proofs() {
    for seq in [3, 4] {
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
        let mut m: Value = serde_json::from_slice(&row.history.proofs[&4]).unwrap();
        let changes = m["changes"].as_array_mut().unwrap();
        match case {
            0 => {
                changes.pop();
            }
            1 => changes[0]["key"] = json!({"other":"task"}),
            2 => changes[1]["afterDigest"] = json!("a".repeat(64)),
            3 => changes[2]["afterDigest"] = Value::Null,
            _ => {
                let mut replacement = plan["changes"][0].clone();
                replacement["beforeDigest"] = replacement["afterDigest"].clone();
                replacement["afterDigest"] = json!("a".repeat(64));
                changes.insert(1, replacement);
            }
        }
        let link = record(
            &mut row,
            4,
            "test-allocation",
            m["predecessor"].clone(),
            m["changes"].as_array().unwrap(),
        );
        relink_controls(&mut row, &["launch", "run", "task"], &link);
        bind_predecessor(&mut row, link);
        assert!(!accepted(&row), "case {case}");
    }
}

#[test]
fn research_bridge_requires_head_but_not_unreferenced_intermediate_proofs() {
    let mut row = fixture();
    let prev = json!({"storageEpoch":row.commit["storageEpoch"],"commitSequence":"5","changeDigest":"a".repeat(64)});
    let other = quota(
        json!({"kind":"run","workspaceId":row.workspace_id,"runId":"other"}),
        RESOURCES[0],
        json!({"used":"0","reserved":"0"}),
    );
    let head = record(&mut row, 6, "test-unrelated", prev, &[other]);
    row.commit["commitSequence"] = json!("7");
    bind_predecessor(&mut row, head);
    assert!(accepted(&row));
    row.history.proofs.remove(&6);
    assert!(!accepted(&row));
}
