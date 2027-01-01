use super::*;

#[path = "report_history_tests.rs"]
mod history;

pub(super) fn other_run() -> Vec<Row> {
    alternate("runId", custody::owners::PEER)
}

pub(super) fn alternate(field: &str, value: &str) -> Vec<Row> {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let mut request = registry["request"].clone();
    let mut identity = prefix["reportAssumption"]["source"]["reportIdentity"].clone();
    identity[field] = json!(value);
    request["stream"][field] = identity[field].clone();
    let report = &mut request["report"];
    report[field] = identity[field].clone();
    report.as_object_mut().unwrap().remove("contentDigest");
    report["contentDigest"] = json!(domain("orkworks.research-report.v1", report).unwrap());
    let object = json!({"body":report,"digest":report["contentDigest"]});
    let mut head = registry["headRow"]["value"].clone();
    head.as_object_mut().unwrap().remove("lastCommit");
    head["head"]["contentDigest"] = report["contentDigest"].clone();
    let mut receipt = registry["receiptRow"]["value"].clone();
    receipt.as_object_mut().unwrap().remove("lastCommit");
    receipt["response"]["acceptedHead"] = head["head"].clone();
    receipt["requestDigest"] =
        json!(domain("orkworks.research-report-request.v1", &request).unwrap());
    let stream = &request["stream"];
    [
        (
            "objects",
            json!({"kind":"research-report","identity":identity}),
            object,
        ),
        ("report_heads", stream.clone(), head),
        (
            "report_receipts",
            json!({"stream":stream,"reportVersion":1}),
            receipt,
        ),
    ]
    .into_iter()
    .map(|(table, key, committed)| Row {
        table,
        key,
        run: json!({"workspaceId":stream["workspaceId"],"runId":stream["runId"]}),
        committed,
    })
    .collect()
}

#[test]
fn a_direct_proof_exposes_an_omission_from_both_retained_ranges() {
    assert!(physical::after_start(|_| {})
        .read(&mut Budget::new())
        .is_some());
    for row in other_run() {
        let e = physical::after_start(|m| {
            m["changes"].as_array_mut().unwrap().push(insert(
                &json!({"table":row.table,"key":row.key,"value":row.committed}),
            ));
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{}", row.table);
    }
}

#[test]
fn a_retained_report_cannot_disappear_since_preparation() {
    for row in other_run() {
        let mut e = example(vec![], |_| {});
        add_prepared(&mut e, row);
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

pub(super) fn add_prepared(e: &mut Example, row: Row) {
    let p = &mut e.local.p;
    let rows = &mut p.inventory.as_mut().unwrap().retained;
    p.retained_usage.as_mut().unwrap().report.workspace += retained_tests::size(&row);
    rows.index[0].entries.push(retained_tests::entry(&row));
    rows.index[1].offset += 1;
    rows.rows[0].entries.push(row);
    rows.rows[1].offset += 1;
}

fn relink(value: &[u8], link: &Value) -> Vec<u8> {
    let mut body: Value = serde_json::from_slice(value).unwrap();
    body["lastCommit"] = link.clone();
    canonical(&body).unwrap()
}

#[test]
fn report_rows_are_complete_at_the_same_header_even_for_an_empty_family() {
    for table in ["objects", "report_heads", "report_receipts"] {
        let mut e = example(vec![], |_| {});
        let mut probe = e.report_rows.remove(table).unwrap();
        assert!(e.read(&mut Budget::new()).is_none());
        probe[0].view.predecessor = e.after.predecessor.clone();
        e.report_rows.insert(table, probe);
        assert!(e.read(&mut Budget::new()).is_none());

        let mut e = example(other_run(), |_| {});
        assert!(e.read(&mut Budget::new()).is_some());
        let mut pages = e.report_rows.remove(table).unwrap();
        let (key, bytes) = pages[0].entries[0].clone();
        let view = &pages[0].view;
        let link = &view.predecessor;
        let mut forged = link.clone();
        forged["changeDigest"] = json!("b".repeat(64));
        let mut foreign = link.clone();
        foreign["storageEpoch"] = json!("d".repeat(64));
        for wrong in [
            capture(view, vec![(key.clone(), relink(&bytes, &forged))]),
            capture(view, vec![(key.clone(), relink(&bytes, &foreign))]),
            capture(view, vec![]),
            capture(
                view,
                vec![(key.clone(), bytes.clone()), (key.clone(), bytes.clone())],
            ),
            capture(
                view,
                vec![(key.clone(), relink(&bytes, &e.after.predecessor))],
            ),
            capture(
                view,
                vec![(key.clone(), relink(&bytes, &e.local.p.reservation_commit))],
            ),
        ] {
            e.report_rows.insert(table, wrong);
            assert!(e.read(&mut Budget::new()).is_none(), "{table}");
        }
        pages[1].offset = 0;
        e.report_rows.insert(table, pages);
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

#[test]
fn reindexing_an_equal_length_report_cannot_replace_its_original_commitment() {
    for (i, field) in ["digest", "head", "requestDigest"].into_iter().enumerate() {
        let mut e = example(other_run(), |_| {});
        let row = &mut e.retained.rows[0].entries[i];
        let size = retained_tests::size(row);
        if field == "head" {
            row.committed[field]["contentDigest"] = json!("a".repeat(64));
        } else {
            row.committed[field] = json!("a".repeat(64));
        }
        assert_eq!(retained_tests::size(row), size);
        e.retained.index[0].entries[2 - i] = retained_tests::entry(row);
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{field}");
    }
}

fn insertion_of(row: &Row) -> Value {
    insert(&json!({"table":row.table,"key":row.key,"value":row.committed}))
}

// Keep the peer's first report separate from the local launch. Its parent
// has started, and a gap before PLAN leaves the next predecessor unobserved.
pub(super) fn earlier_report(
    rows: Vec<Row>,
    mut effects: Vec<Value>,
    at_h: impl Fn(&mut Vec<Value>),
) -> Example {
    let first = other_run();
    effects.extend(first.iter().map(insertion_of));
    effects.sort_by_cached_key(|c| (c["table"].to_string(), canonical(&c["key"]).unwrap()));
    let mut e = with_proofs(rows, |seq, m| {
        if seq == H {
            let changes = m["changes"].as_array_mut().unwrap();
            changes.retain(|c| !effects.contains(c));
            at_h(changes);
        }
    });
    let prev = drafts::link(&e.roots[&PEER_START]);
    let proof = canonical(&json!({"schemaVersion":7,"workspaceId":"workspace-1",
        "storageEpoch":prev["storageEpoch"],"commitSequence":EARLY.to_string(),
        "predecessor":prev,"commandKind":"test-only","claim":null,"changes":effects}))
    .unwrap();
    let link = drafts::link(&proof);
    assert!(e.roots.insert(EARLY, proof).is_none());
    // A correction at H keeps the first object and receipt but updates the head.
    for row in first {
        let bytes = &mut e.report_rows.get_mut(row.table).unwrap()[0].entries[0].1;
        if row.table != "report_heads"
            || serde_json::from_slice::<Value>(bytes).unwrap()["head"] == row.committed["head"]
        {
            *bytes = relink(bytes, &link);
        }
    }
    e
}

// The other run's report keys require the proof before H. Its
// immediate predecessor is outside this projection.
pub(super) fn report_before_h(
    mut rows: Vec<Row>,
    mut effects: Vec<Value>,
    at_h: &[Value],
) -> (Example, Value) {
    let prev = prior_predecessor();
    let reports = other_run();
    effects.extend(reports.iter().map(insertion_of));
    effects.sort_by_cached_key(|v| (v["table"].to_string(), canonical(&v["key"]).unwrap()));
    rows.extend(reports);
    let manifest = json!({"schemaVersion":7,"workspaceId":"workspace-1",
        "storageEpoch":prev["storageEpoch"],"commitSequence":PRIOR.to_string(),"predecessor":prev,
        "commandKind":"test-only","claim":null,"changes":effects});
    let link = json!({"storageEpoch":prev["storageEpoch"],"commitSequence":PRIOR.to_string(),
        "changeDigest":domain(CHANGE_DOMAIN, &manifest).unwrap()});
    let mut e = with_proofs(rows, |seq, m| {
        if seq == H {
            m["predecessor"] = link.clone();
            let changes = m["changes"].as_array_mut().unwrap();
            changes.retain(|c| !effects.contains(c));
            changes.extend_from_slice(at_h);
        }
    });
    assert!(e.local.verify().is_some());
    for pages in e.report_rows.values_mut() {
        pages[0].entries[0].1 = relink(&pages[0].entries[0].1, &link);
    }
    (e, manifest)
}

#[test]
fn linked_reports_require_their_own_proof_but_not_every_predecessor() {
    let (mut e, manifest) = report_before_h(vec![], vec![], &[]);
    assert!(e.read(&mut Budget::new()).is_none());
    e.local.proofs.insert(PRIOR, canonical(&manifest).unwrap());
    assert!(e.read(&mut Budget::new()).is_some());
    let pages = e.report_rows.get_mut("report_heads").unwrap();
    pages[0].entries[0].1 = relink(&pages[0].entries[0].1, &e.before.predecessor);
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn preparation_must_keep_an_earlier_proven_report_intact() {
    for replace in [false, true] {
        let mut e = earlier_report(other_run(), vec![], |_| {});
        assert!(e.read(&mut Budget::new()).is_none());
        for mut row in other_run() {
            if replace && row.table == "report_receipts" {
                row.committed["requestDigest"] = json!("d".repeat(64));
            }
            add_prepared(&mut e, row);
        }
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), !replace);
    }
}

#[test]
fn a_later_proof_cannot_rewrite_or_invent_a_head_at_h() {
    let head = insertion_of(&other_run()[1]);
    for (retained, before, accepted) in [
        (true, head["afterDigest"].clone(), true),
        (true, json!("e".repeat(64)), false),
        (true, Value::Null, false),
        (false, head["afterDigest"].clone(), false),
        (false, Value::Null, true),
    ] {
        let mut e = example(if retained { other_run() } else { vec![] }, |_| {});
        let original = e.read(&mut Budget::new()).unwrap();
        let mut change = head.clone();
        change["beforeDigest"] = before;
        change["afterDigest"] = json!("f".repeat(64));
        let later = reassess_with(&mut e.local, |changes| changes.insert(0, change));
        e.local.proofs.insert(LATER, later);
        assert!(e.local.verify().is_some());
        let reread = e.read(&mut Budget::new());
        assert_eq!(reread.is_some(), accepted, "retained {retained}");
        if let Some(binding) = reread {
            assert_eq!(binding.response, original.response);
        }
    }
}

#[test]
fn each_retained_row_needs_both_its_link_and_its_own_effect() {
    for row in other_run() {
        let table = row.table;
        let effect = insertion_of(&row);
        let mut e = with_proofs(other_run(), |seq, m| {
            if seq == H {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|c| c != &effect);
            }
        });
        // H still proves the other rows. Pointing to it is insufficient.
        assert!(e.local.verify().is_some());
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "{table} missing effect"
        );
        let view = &e.retained.rows[0].view;
        e.report_rows.insert(table, capture(view, vec![]));
        assert!(e.read(&mut Budget::new()).is_none(), "{table} unlinked");

        // Conversely the link and its proof cannot substitute for retention.
        let mut missing = example(other_run(), |_| {});
        let rows = &mut missing.retained;
        rows.rows[0]
            .entries
            .retain(|r| r.table != table || r.key != row.key);
        rows.index[0]
            .entries
            .retain(|r| r.table != table || r.key != canonical(&row.key).unwrap());
        rows.rows[1].offset -= 1;
        rows.index[1].offset -= 1;
        assert!(
            missing.read(&mut Budget::new()).is_none(),
            "{table} missing row"
        );
    }
}
