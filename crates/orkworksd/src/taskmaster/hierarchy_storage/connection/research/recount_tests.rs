use super::discovery::{Budget, IndexEntry, Inventory, Page, Ranges, View, FAMILIES};
use super::recount::{Occurrence, Source};
use super::{domain, tests::fixture, ResearchPreparation};
use crate::taskmaster::root_bootstrap::wire::{canonical, hash};
use serde_json::{json, Value};

pub(super) fn history(row: &mut ResearchPreparation) {
    let view = View {
        workspace: row.workspace_id.clone(),
        predecessor: row.authorization["body"]["intent"]["expectedCommit"].clone(),
    };
    let ranges = FAMILIES
        .map(|name| {
            (
                name,
                Ranges {
                    owners: vec![end(&view)],
                    sources: vec![end(&view)],
                },
            )
        })
        .into();
    row.inventory = Some(Inventory {
        view,
        ranges,
        retained: Default::default(),
        budget: Budget::new(),
    });
}

fn end<T>(view: &View) -> Page<T> {
    Page {
        view: view.clone(),
        offset: 0,
        entries: vec![],
    }
}

pub(super) fn rebind(h: &mut Inventory, link: Value) {
    h.view.predecessor = link;
    for r in h.ranges.values_mut() {
        for page in &mut r.sources {
            page.view = h.view.clone();
        }
        for page in &mut r.owners {
            page.view = h.view.clone();
        }
    }
}

fn receipts(h: &mut Inventory) -> &mut Ranges {
    h.ranges.get_mut("receipt_slots").unwrap()
}

pub(super) fn add(inventory: &mut Inventory, key: Value, source: Source) {
    let owner = match &source {
        Source::Object { .. } if key["kind"] == "assignment-evaluation-artifact" => {
            &key["identity"]["producerAssignment"]
        }
        Source::Object { .. } => &key["identity"]["assignmentIdentity"],
        Source::Mapping(_) => &key["producerAssignment"],
        Source::Debit(intent) => &intent["reviewerAssignment"],
        _ => &key["assignmentIdentity"],
    };
    let r = inventory.ranges.get_mut(source.table()).unwrap();
    if r.owners.len() == 1 {
        r.owners.insert(0, end(&inventory.view));
        r.sources.insert(0, end(&inventory.view));
    }
    r.owners[1].offset += 1;
    r.sources[1].offset += 1;
    r.owners[0].entries.push(IndexEntry {
        key: canonical(&key).unwrap(),
        owner: owner.clone(),
    });
    r.sources[0].entries.push(Occurrence { key, source });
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
            receipts(h).sources[0].entries.pop();
        },
        |h| {
            receipts(h).owners[0].entries.pop();
        },
        |h| {
            let rows = &mut receipts(h).sources[0].entries;
            rows[1].key = rows[0].key.clone();
        },
        |h| {
            let entries = &mut receipts(h).owners[0].entries;
            entries[1].key = entries[0].key.clone();
        },
        |h| receipts(h).sources[0].entries[0].source = Source::Receipt { consumed: false },
        |h| h.view.predecessor["commitSequence"] = json!("1"),
        |h| {
            receipts(h).sources.remove(0);
            receipts(h).owners.remove(0);
        },
        |h| {
            receipts(h).owners.pop();
        },
        |h| {
            receipts(h).sources.pop();
        },
        |h| receipts(h).sources[0].view.workspace = "stale".into(),
        |h| receipts(h).owners[1].view.predecessor["commitSequence"] = json!("1"),
        |h| {
            h.ranges.remove("objects");
        },
        |h| h.ranges.get_mut("payloads").unwrap().sources.clear(),
        |h| {
            let view = h.view.clone();
            receipts(h).owners.insert(0, end(&view));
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
    h.view.workspace = subject["workspaceId"].as_str().unwrap().to_owned();
    rebind(h, h.view.predecessor.clone());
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
    if let Source::Object { body, digest } =
        &mut h.ranges.get_mut("objects").unwrap().sources[0].entries[0].source
    {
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
    let r = h.ranges.get_mut("payloads").unwrap();
    r.owners[0].entries.remove(2);
    r.sources[0].entries.remove(2);
    r.sources[1].offset -= 1;
    r.owners[1].offset -= 1;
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
    if let Source::Debit(intent) = &mut h.ranges.get_mut("artifact_read_debits").unwrap().sources[0]
        .entries
        .last_mut()
        .unwrap()
        .source
    {
        intent["replyBound"] = json!("1");
    }
    assert!(h.recount(&row.frozen).is_none());
}

#[test]
fn research_bridge_counts_both_sides_and_range_exhaustion() {
    let mut row = fixture();
    let h = row.inventory.as_mut().unwrap();
    for child in ["old-a", "old-b"] {
        let mut owner = row.frozen.clone();
        owner["childSessionId"] = json!(child);
        for slot in 0..1024 {
            add(
                h,
                json!({"assignmentIdentity":owner,"slotId":slot}),
                Source::Receipt { consumed: true },
            );
        }
    }
    // 2,048 sources and 2,048 index entries leave no room for range probes.
    assert!(h.recount(&row.frozen).is_none());
}

#[test]
fn research_bridge_discovery_counts_pages_and_end_probes_across_families() {
    let mut row = super::ledger_tests::charged();
    let h = row.inventory.as_mut().unwrap();
    let view = h.view.clone();
    let r = receipts(h);
    let second = r.sources[0].entries.pop().unwrap();
    r.sources.insert(
        1,
        Page {
            view,
            offset: 1,
            entries: vec![second],
        },
    );
    // Ten terminal probes, three nonempty pages and four entries.
    for _ in 0..4096 - 17 {
        h.budget.observe().unwrap();
    }
    assert!(h.recount(&row.frozen).is_some());
    h.budget.observe().unwrap();
    assert!(h.recount(&row.frozen).is_none());
}

#[test]
fn research_bridge_discovery_applies_one_byte_budget_to_all_projections() {
    let mut row = super::ledger_tests::charged();
    let h = row.inventory.as_mut().unwrap();
    let r = receipts(h);
    let cost: usize = r.owners[0]
        .entries
        .iter()
        .map(|e| 3 * e.key.len() + canonical(&e.owner).unwrap().len())
        .sum::<usize>()
        + b"truefalse".len();
    h.budget.charge(16 * 1024 * 1024 - cost).unwrap();
    assert!(h.recount(&row.frozen).is_some());
    h.budget.charge(1).unwrap();
    assert!(h.recount(&row.frozen).is_none());
}

#[test]
fn research_bridge_rejects_missing_pages_even_when_both_ranges_agree() {
    let mut row = super::ledger_tests::charged();
    let h = row.inventory.as_mut().unwrap();
    let r = receipts(h);
    r.sources.remove(0);
    r.owners.remove(0);
    assert!(h.recount(&row.frozen).is_none());
}
