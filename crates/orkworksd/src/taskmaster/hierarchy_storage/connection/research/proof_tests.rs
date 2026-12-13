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
    let changes: Vec<_> = [
            ("ordinary_child_lineage", p, lineage),
            ("research_attachments", &p["childSessionId"], json!({"schemaVersion":1,"body":row.attachment})),
            ("research_objects", &object["key"], json!({"body":row.source,"digest":object["digest"]})),
            ("research_preparation_authorizations", p, authorization.clone()),
            ("summary_state",p,json!({"subjectRevision":"1","row":null,"checkpoint":null,"admission":"never-initialized"})),
        ].into_iter().map(|(table,key,body)| {
            let digest = domain("orkworks.hierarchy-storage-row.v7", &json!({"table":table,"key":key,"body":body})).unwrap();
            json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":digest})
        }).collect();
    row.peer_changes = vec![changes[4].clone()];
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
            let duplicate = m["changes"][1].clone();
            m["changes"].as_array_mut().unwrap().insert(1, duplicate);
        },
        |m| m["changes"].as_array_mut().unwrap().swap(1, 2),
        |m| m["changes"][1]["beforeDigest"] = json!("1".repeat(64)),
        |m| m["changes"][2]["key"]["kind"] = json!("child-assignment-source"),
        |m| m["changes"][3]["extra"] = json!(true),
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
    for index in 0..5 {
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
    // Independent Python hashlib vector over the canonical five changes.
    assert_eq!(
        row.commit["changeDigest"],
        "6b3beba333845d3361978622e4a5b020b6b0db09ca61a36d8abb1ff696e2af45"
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
