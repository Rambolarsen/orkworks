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
            ("research_attachments", &p["childSessionId"], json!({"schemaVersion":1,"body":row.attachment})),
            ("research_objects", &object["key"], json!({"body":row.source,"digest":object["digest"]})),
            ("research_preparation_authorizations", p, authorization.clone()),
            ("summary_state",p,json!({"subjectRevision":"1","row":null,"checkpoint":null,"admission":"never-initialized"})),
        ].into_iter().map(|(table,key,body)| {
            let digest = domain("orkworks.hierarchy-storage-row.v7", &json!({"table":table,"key":key,"body":body})).unwrap();
            json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":digest})
        }).collect();
    row.peer_changes = vec![changes.last().unwrap().clone()];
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
    let manifest = json!({
        "schemaVersion":7,"workspaceId":row.workspace_id,"storageEpoch":row.commit["storageEpoch"],
        "commitSequence":row.commit["commitSequence"],"predecessor":authorization["body"]["intent"]["expectedCommit"],
        "commandKind":"research-source-attach","claim":null,"changes":changes
    });
    relink(row, &manifest);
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
        |m| m["commitSequence"] = json!("5"),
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
        |m| m["changes"][6]["beforeDigest"] = json!("1".repeat(64)),
        |m| m["changes"][7]["key"]["kind"] = json!("child-assignment-source"),
        |m| m["changes"][8]["extra"] = json!(true),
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
    for index in 0..10 {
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
    // Independent Python hashlib vector over the canonical ten changes.
    assert_eq!(
        row.commit["changeDigest"],
        "55af139d701beaa0eda01292dfad76ccc03231d95dd0a6c0184b499341368d1a"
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
    row.commit["commitSequence"] = json!("5");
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
        .retain(|c| c["table"] != "quota_usage");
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
    m["changes"].as_array_mut().unwrap().insert(6, change);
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
