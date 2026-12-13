use super::recount::{Inventory, Occurrence, Source};
use super::{domain, tests::fixture, ResearchPreparation};
use crate::taskmaster::root_bootstrap::wire::{canonical, hash};
use serde_json::{json, Value};

pub(super) fn history(row: &mut ResearchPreparation) {
    row.inventory = Some(Inventory {
        predecessor: row.authorization["body"]["intent"]["expectedCommit"].clone(),
        expected: Default::default(),
        rows: vec![],
    });
}

fn add(inventory: &mut Inventory, key: Value, source: Source) {
    let owner = match &source {
        Source::Object { .. } if key["kind"] == "assignment-evaluation-artifact" => {
            &key["identity"]["producerAssignment"]
        }
        Source::Object { .. } => &key["identity"]["assignmentIdentity"],
        Source::Mapping(_) => &key["producerAssignment"],
        Source::Debit(intent) => &intent["reviewerAssignment"],
        _ => &key["assignmentIdentity"],
    };
    inventory
        .expected
        .insert((source.table(), canonical(&key).unwrap()), owner.clone());
    inventory.rows.push(Occurrence { key, source });
}

pub(super) fn slots(row: &mut ResearchPreparation) {
    let mut owner = row.frozen.clone();
    owner["childSessionId"] = json!("previous-child");
    owner["reservationId"] = json!("previous-reservation");
    for (slot_id, consumed) in [(0, true), (1, false)] {
        add(
            row.inventory.as_mut().unwrap(),
            json!({"assignmentIdentity":owner,"slotId":slot_id}),
            Source::Receipt { consumed },
        );
    }
}

#[test]
fn research_bridge_recounts_receipts_and_requires_exact_coverage() {
    let changes: &[fn(&mut Inventory)] = &[
        |h| {
            h.rows.pop();
        },
        |h| h.expected.clear(),
        |h| h.rows[1].key = h.rows[0].key.clone(),
        |h| h.rows[0].source = Source::Receipt { consumed: false },
        |h| h.predecessor["commitSequence"] = json!("1"),
        |h| {
            h.rows.clear();
            h.expected.clear();
        },
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut row = super::ledger_tests::charged();
        change(row.inventory.as_mut().unwrap());
        assert!(
            !row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()),
            "case {i}"
        );
    }
}

#[test]
fn research_bridge_recounts_archived_candidate_and_result_across_runs() {
    let packet: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/hierarchy-empty-output-profile.json"
    )))
    .unwrap();
    let mut row = fixture();
    let h = row.inventory.as_mut().unwrap();
    let subject = &packet["profile"]["assignmentIdentity"];
    for (name, kind) in [
        ("candidate", "assignment-result-candidate"),
        ("result", "assignment-result"),
    ] {
        let body: Value = serde_json::from_str(
            packet["sources"][format!("{name}Canonical")]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let digest = packet["sources"][format!("{name}Digest")].clone();
        let identity = if name == "candidate" {
            json!({"assignmentIdentity":subject,"candidateDigest":digest})
        } else {
            json!({"assignmentIdentity":subject,"resultRevision":1,"resultDigest":digest})
        };
        add(
            h,
            json!({"kind":kind,"identity":identity}),
            Source::Object { body, digest },
        );
    }
    let mut child = row.frozen.clone();
    child["workspaceId"] = subject["workspaceId"].clone();
    let totals = h.recount(&child).unwrap();
    assert_eq!(totals["assignment-record-bytes"].workspace, (1362, 0));
    assert_eq!(totals["assignment-record-bytes"].run, (0, 0));
    child["runId"] = subject["runId"].clone();
    assert_eq!(
        h.recount(&child).unwrap()["assignment-record-bytes"].run,
        (1362, 0)
    );
    assert!(h.recount(&row.frozen).is_none());
    if let Source::Object { body, digest } = &mut h.rows[0].source {
        body["assignmentIdentity"]["runId"] = json!("other-run");
        *digest = json!(domain("orkworks.assignment-result-candidate.v1", body).unwrap());
    }
    assert!(h.recount(&child).is_none());
}

#[test]
fn research_bridge_counts_equal_payloads_and_requires_empty_payloads() {
    let mut row = fixture();
    let h = row.inventory.as_mut().unwrap();
    let mut owner = row.frozen.clone();
    owner["childSessionId"] = json!("older");
    let mut outputs = vec![];
    for (name, bytes) in [("a", "same"), ("b", "same"), ("c", "")] {
        outputs.push(json!({"state":"present","declarationId":name,"sizeBytes":bytes.len(),"contentDigest":hash(bytes)}));
        add(
            h,
            json!({"assignmentIdentity":owner,"resultRevision":1,"declarationId":name}),
            Source::Payload(bytes.as_bytes().to_vec()),
        );
    }
    let body =
        json!({"schemaVersion":1,"assignmentIdentity":owner,"resultRevision":1,"outputs":outputs});
    let digest = json!(domain("orkworks.assignment-result.v1", &body).unwrap());
    add(
        h,
        json!({"kind":"assignment-result","identity":{"assignmentIdentity":owner,"resultRevision":1,"resultDigest":digest}}),
        Source::Object { body, digest },
    );
    assert_eq!(
        h.recount(&row.frozen).unwrap()["result-payload-bytes"].run,
        (8, 0)
    );
    let empty = h.rows.remove(2);
    h.expected
        .remove(&("payloads", canonical(&empty.key).unwrap()));
    assert!(h.recount(&row.frozen).is_none());
}

#[test]
fn research_bridge_charges_artifact_mapping_versions_and_each_read_to_producer() {
    let mut row = fixture();
    let h = row.inventory.as_mut().unwrap();
    let mut owner = row.frozen.clone();
    owner["runId"] = json!("previous-run");
    let key = json!({"producerAssignment":owner,"declarationId":"out"});
    let mapping =
        json!({"schemaVersion":1,"artifactId":"a","target":{"assignmentIdentity":row.frozen}});
    let mut expected = canonical(&key).unwrap().len() + canonical(&mapping).unwrap().len();
    add(h, key, Source::Mapping(mapping));
    for version in 1..=2 {
        let identity = json!({"producerAssignment":owner,"declarationId":"out","artifactId":"a","version":version});
        let key = json!({"kind":"assignment-evaluation-artifact","identity":identity});
        let mut body = identity;
        body["sizeBytes"] = json!(123);
        body["schemaVersion"] = json!(1);
        body["contentDigest"] = json!("f".repeat(64));
        let digest = json!(domain("orkworks.assignment-evaluation-artifact.v1", &body).unwrap());
        expected += 123
            + canonical(&key).unwrap().len()
            + canonical(&json!({"body":body,"digest":digest}))
                .unwrap()
                .len();
        add(h, key, Source::Object { body, digest });
    }
    let descriptor =
        json!({"artifactId":"a","version":1,"sizeBytes":123,"contentDigest":"f".repeat(64)});
    let bound = 123
        + canonical(&json!({"schemaVersion":1,"artifact":descriptor,"evaluation":null}))
            .unwrap()
            .len()
        - 4;
    for sequence in ["1", "2"] {
        let permit = json!({"sidecarGeneration":"d".repeat(64),"sequence":sequence});
        let intent = json!({"descriptor":descriptor,"reviewerAssignment":owner,"replyBound":bound.to_string()});
        add(h, permit, Source::Debit(intent));
    }
    let totals = h.recount(&row.frozen).unwrap();
    assert_eq!(
        totals["evaluation-artifact-bytes"].workspace,
        (expected as u64, 0)
    );
    assert_eq!(
        totals["evaluation-artifact-read-bytes"].workspace,
        (2 * bound as u64, 0)
    );
    assert_eq!(totals["evaluation-artifact-read-bytes"].run, (0, 0));
    if let Source::Debit(intent) = &mut h.rows.last_mut().unwrap().source {
        intent["replyBound"] = json!("1");
    }
    assert!(h.recount(&row.frozen).is_none());
}
