use super::{domain, tests::fixture, ResearchPreparation};
use serde_json::{json, Value};

// The authorization packet supplies component bytes, not an original
// manifest. Build a bounded membership example with one independent peer.
// This does not model all effects or qualify a storage profile.
pub(super) fn attach_proof(row: &mut ResearchPreparation) {
    let p = &row.frozen;
    let mut lineage = row.lineage.clone();
    lineage["linkage"]
        .as_object_mut()
        .unwrap()
        .remove("preparationCommit");
    let mut authorization = row.authorization.clone();
    authorization.as_object_mut().unwrap().remove("lastCommit");
    let object = &authorization["body"]["intent"]["producerSource"];
    let mut changes: Vec<_> = [
        ("ordinary_child_lineage", p, lineage),
        (
            "research_attachments",
            &p["childSessionId"],
            json!({"schemaVersion":1,"body":row.attachment}),
        ),
        (
            "research_objects",
            &object["key"],
            json!({"body":row.source,"digest":object["digest"]}),
        ),
        (
            "research_preparation_authorizations",
            p,
            authorization.clone(),
        ),
    ]
    .into_iter()
    .map(|(table, key, body)| {
        let digest = domain(
            "orkworks.hierarchy-storage-row.v7",
            &json!({"table":table,"key":key,"body":body}),
        )
        .unwrap();
        json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":digest})
    })
    .collect();
    // One independently supplied accounting example. Neither its amounts
    // nor this bounded packet establish complete control accounting.
    let owner = json!({"kind":"run","workspaceId":row.workspace_id,"runId":p["runId"]});
    let control = |n: &str| {
        quota(
            owner.clone(),
            "child-control-retained-bytes",
            json!({"used":n,"reserved":"0"}),
        )
    };
    let mut peer = control("11");
    peer["beforeDigest"] = control("10")["afterDigest"].clone();
    row.peer_changes = vec![peer.clone()];
    changes.push(peer);
    changes.extend(row.prepared_changes().unwrap());
    changes.splice(
        1..1,
        RESOURCES.map(|resource| {
            quota(
                json!({"kind":"assignment","assignmentIdentity":p}),
                resource,
                json!({"used":"0","reserved":"0"}),
            )
        }),
    );
    order(&mut changes);
    let manifest = json!({
        "schemaVersion":7,"workspaceId":row.workspace_id,"storageEpoch":row.commit["storageEpoch"],
        "commitSequence":row.commit["commitSequence"],"predecessor":authorization["body"]["intent"]["expectedCommit"],
        "commandKind":"research-source-attach","claim":null,"changes":changes
    });
    relink(row, &manifest);
}

fn order(changes: &mut [Value]) {
    changes.sort_by_cached_key(|c| {
        let (table, key) = super::proof::change_key(c).unwrap();
        (table.to_owned(), key)
    });
}

fn relink(row: &mut ResearchPreparation, manifest: &Value) {
    row.manifest = crate::taskmaster::root_bootstrap::wire::canonical(manifest).unwrap();
    let digest = domain("orkworks.hierarchy-storage-change.v7", manifest).unwrap();
    set_digest(row, &digest);
}

fn set_digest(row: &mut ResearchPreparation, digest: &str) {
    row.commit["changeDigest"] = json!(digest);
    row.authorization["lastCommit"] = row.commit.clone();
    row.attachment_commit = row.commit.clone();
    row.source_commit = row.commit.clone();
    row.member["preparationCommit"] = row.commit.clone();
    row.lineage["linkage"]["preparationCommit"] = row.commit.clone();
}

fn accepted(row: &ResearchPreparation) -> bool {
    row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap())
}

#[test]
fn research_bridge_rejects_rehashed_manifest_substitutions() {
    let changes: &[fn(&mut Value)] = &[
        |m| m["workspaceId"] = json!("other"),
        |m| m["storageEpoch"] = json!("a".repeat(64)),
        |m| m["schemaVersion"] = json!(6),
        |m| m["commandKind"] = json!("child-source-attach"),
        |m| m["claim"] = json!({}),
        |m| m["predecessor"]["changeDigest"] = json!("0".repeat(64)),
        |m| m["commitSequence"] = json!("6"),
        |m| {
            m["changes"].as_array_mut().unwrap().remove(0);
        },
        |m| {
            m["changes"].as_array_mut().unwrap().pop();
        },
        |m| {
            let duplicate = m["changes"][6].clone();
            m["changes"].as_array_mut().unwrap().insert(6, duplicate);
        },
        |m| m["changes"].as_array_mut().unwrap().swap(6, 7),
        |m| m["changes"][7]["beforeDigest"] = json!("1".repeat(64)),
        |m| m["changes"][9]["key"]["kind"] = json!("child-assignment-source"),
        |m| m["changes"][10]["extra"] = json!(true),
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut row = fixture();
        let mut manifest: Value = serde_json::from_slice(&row.manifest).unwrap();
        change(&mut manifest);
        relink(&mut row, &manifest);
        assert!(!accepted(&row), "mutation {index}");
    }
}

#[test]
fn research_bridge_rejects_wrong_row_commitments_even_when_relinked() {
    for index in 0..15 {
        let mut row = fixture();
        let mut manifest: Value = serde_json::from_slice(&row.manifest).unwrap();
        manifest["changes"][index]["afterDigest"] = json!("0".repeat(64));
        relink(&mut row, &manifest);
        assert!(!accepted(&row), "change {index}");
    }
}

#[test]
fn research_bridge_requires_exact_manifest_bytes_and_original_digest() {
    let mut row = fixture();
    // Independent Python hashlib vector over the canonical fifteen changes.
    assert_eq!(
        row.commit["changeDigest"],
        "c0e730722a85917dee13f00ce1416f6b17f67cbc552cf571aeb043d26fe1e585"
    );
    assert!(accepted(&row));
    set_digest(&mut row, &"0".repeat(64));
    assert!(!accepted(&row));
    let mut row = fixture();
    row.manifest.push(b' ');
    assert!(!accepted(&row));
    let mut row = fixture();
    row.manifest.clear();
    assert!(!accepted(&row));
    let mut row = fixture();
    row.peer_changes.clear();
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_rejects_skipped_sequence_even_if_every_link_agrees() {
    let mut row = fixture();
    row.commit["commitSequence"] = json!("6");
    attach_proof(&mut row);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_assignment_quota_inserts() {
    let mut row = fixture();
    let mut manifest: Value = serde_json::from_slice(&row.manifest).unwrap();
    manifest["changes"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["key"]["owner"]["kind"] != "assignment");
    relink(&mut row, &manifest);
    assert!(!accepted(&row));
}

pub(super) const RESOURCES: [&str; 5] = [
    "assignment-record-bytes",
    "evaluation-artifact-bytes",
    "evaluation-artifact-read-bytes",
    "reporting-receipt-bytes",
    "result-payload-bytes",
];

pub(super) fn quota(owner: Value, resource: &str, body: Value) -> Value {
    let key = json!({"owner":owner,"resource":resource});
    let hash = domain(
        "orkworks.hierarchy-storage-row.v7",
        &json!({"table":"quota_usage","key":key,"body":body}),
    )
    .unwrap();
    json!({"table":"quota_usage","key":key,"beforeDigest":null,"afterDigest":hash})
}

#[test]
fn research_bridge_rejects_missing_or_substituted_quota() {
    for index in 1..=5 {
        let mut row = fixture();
        let mut m: Value = serde_json::from_slice(&row.manifest).unwrap();
        m["changes"].as_array_mut().unwrap().remove(index);
        relink(&mut row, &m);
        assert!(!accepted(&row));
    }
    let mut row = fixture();
    let mut m: Value = serde_json::from_slice(&row.manifest).unwrap();
    let owner = m["changes"][1]["key"]["owner"].clone();
    for body in [
        json!({"used":"1","reserved":"0"}),
        json!({"used":"0","reserved":"1"}),
        json!({"used":0,"reserved":0}),
    ] {
        m["changes"][1] = quota(owner.clone(), RESOURCES[0], body);
        relink(&mut row, &m);
        assert!(!accepted(&row));
    }
    let zero = json!({"used":"0","reserved":"0"});
    m["changes"][1] = quota(owner.clone(), RESOURCES[0], zero.clone());
    m["changes"][1]["beforeDigest"] = json!("1".repeat(64));
    relink(&mut row, &m);
    assert!(!accepted(&row));
    let mut other = owner;
    other["assignmentIdentity"]["taskVersion"] = json!(3);
    m["changes"][1] = quota(other, RESOURCES[0], zero);
    relink(&mut row, &m);
    assert!(!accepted(&row));
}

fn accepts_peer(change: Value) -> bool {
    let mut row = fixture();
    let mut m: Value = serde_json::from_slice(&row.manifest).unwrap();
    row.peer_changes.push(change.clone());
    let changes = m["changes"].as_array_mut().unwrap();
    changes.push(change);
    order(changes);
    relink(&mut row, &m);
    accepted(&row)
}

#[test]
fn research_bridge_protects_existing_quota_balances_from_peer_changes() {
    let p = fixture().frozen;
    for owner in [
        json!({"kind":"run","workspaceId":p["workspaceId"],"runId":p["runId"]}),
        json!({"kind":"workspace","workspaceId":p["workspaceId"]}),
    ] {
        for resource in RESOURCES {
            let mut reset = quota(owner.clone(), resource, json!({"used":"0","reserved":"0"}));
            assert!(!accepts_peer(reset.clone()));
            reset["beforeDigest"] = json!("1".repeat(64));
            assert!(!accepts_peer(reset));
        }
        let mut retained = quota(
            owner,
            "child-source-retained-bytes",
            json!({"used":"1","reserved":"0"}),
        );
        retained["beforeDigest"] = json!("1".repeat(64));
        assert!(accepts_peer(retained));
    }
    assert!(!accepts_peer(quota(
        json!({"kind":"assignment","assignmentIdentity":p}),
        "unexpected",
        json!({"used":"0","reserved":"0"})
    )));
}

#[test]
fn research_bridge_rejects_substituted_summary_even_if_peers_agree() {
    let mut row = fixture();
    let mut m: Value = serde_json::from_slice(&row.manifest).unwrap();
    let summary = m["changes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["table"] == "summary_state")
        .unwrap();
    summary["afterDigest"] = json!("1".repeat(64));
    row.peer_changes.retain(|c| c["table"] != "summary_state");
    row.peer_changes.push(summary.clone());
    relink(&mut row, &m);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_prepared_controls() {
    for table in [
        "research_launch_controls",
        "research_session_states",
        "research_run_controls",
        "research_task_controls",
    ] {
        let mut row = fixture();
        let mut m: Value = serde_json::from_slice(&row.manifest).unwrap();
        m["changes"]
            .as_array_mut()
            .unwrap()
            .retain(|c| c["table"] != table);
        relink(&mut row, &m);
        assert!(!accepted(&row), "{table}");
    }
}

#[test]
fn research_bridge_derives_initialized_summary_and_replacements() {
    let mut row = fixture();
    row.summary_usage.count = 0;
    row.summary_usage.row_bytes = 0;
    row.summary_usage.lineage_bytes = 0;
    attach_proof(&mut row);
    // Independent Python hashlib vector including 1,485 row and 955 material bytes.
    assert_eq!(
        row.commit["changeDigest"],
        "0df09539e4c670f97e03d462d1950ee1b4b872e4156f1766b573ad1c243fa50f"
    );
    assert!(accepted(&row));
    let m: Value = serde_json::from_slice(&row.manifest).unwrap();
    for index in 0..18 {
        let mut changed = m.clone();
        changed["changes"][index]["beforeDigest"] = json!("b".repeat(64));
        relink(&mut row, &changed);
        assert!(!accepted(&row), "change {index}");
    }
    relink(&mut row, &m);
    row.summary_usage.count = 1;
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_summary_capacity_at_original_predecessor() {
    let mut row = fixture();
    row.summary_usage.count = 4095;
    row.summary_usage.row_bytes = 256 * 1024 * 1024 - 1485;
    row.summary_usage.lineage_bytes = 64 * 1024 * 1024 - 955;
    assert!(!accepted(&row));
    attach_proof(&mut row);
    assert!(accepted(&row));
    row.summary_usage.row_bytes += 1;
    assert!(!accepted(&row));
    attach_proof(&mut row);
    assert!(accepted(&row));
    row.summary_usage.row_bytes -= 1;
    row.summary_usage.lineage_bytes += 1;
    assert!(accepted(&row));
    row.summary_usage.lineage_bytes = 64 * 1024 * 1024 + 1;
    assert!(!accepted(&row));
    row.summary_usage.lineage_bytes = 64 * 1024 * 1024;
    row.summary_usage.predecessor["commitSequence"] = json!("2");
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_denies_control_version_exhaustion_and_early_spawn() {
    for (name, field, value) in [
        ("run", "runVersion", json!(2147483647)),
        ("task", "taskVersion", json!(2147483647)),
        ("launch", "spawnRuntime", json!({})),
        ("task", "status", json!("running")),
    ] {
        let mut row = fixture();
        row.authorization["body"]["intent"]["controls"][name]["value"]["body"][field] = value;
        assert!(row.prepared_changes().is_none());
    }
}

#[test]
fn research_bridge_rejects_unavailable_preparation_snapshots_and_peer_effects() {
    let cases: &[fn(&mut ResearchPreparation)] = &[
        |r| {
            r.authorization["body"]["intent"]["controls"]["task"]["value"]["body"]
                .as_object_mut()
                .unwrap()
                .remove("coordinationResult");
        },
        |r| {
            r.authorization["body"]["intent"]["controls"]["run"]["value"]["lastCommit"] =
                r.commit.clone()
        },
        |r| {
            r.authorization["body"]["intent"]["controls"]["launch"]["value"]["body"]["unexpected"] =
                json!(1)
        },
        |r| {
            r.authorization["body"]["intent"]["controls"]["plan"]["value"]["body"]["status"] =
                json!("retired")
        },
        |r| {
            r.authorization["body"]["intent"]["controls"]["run"]["value"]["body"]["state"] =
                json!("paused")
        },
        |r| r.source["rubric"]["dimensions"] = json!([]),
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut row = fixture();
        change(&mut row);
        assert!(row.prepared_changes().is_none(), "case {i}");
    }
    for table in [
        "pending_material",
        "research_plan_controls",
        "research_runtime_attachments",
        "summary_state",
    ] {
        assert!(!accepts_peer(
            json!({"table":table,"key":"other","beforeDigest":null,"afterDigest":"a".repeat(64)})
        ));
    }
    for name in [
        "summary-pending-count",
        "summary-row-count",
        "summary-row-bytes",
        "summary-lineage-bytes",
    ] {
        assert!(!accepts_peer(quota(
            json!({"kind":"workspace","workspaceId":"workspace-1"}),
            name,
            json!({"used":"1","reserved":"0"})
        )));
    }
}
