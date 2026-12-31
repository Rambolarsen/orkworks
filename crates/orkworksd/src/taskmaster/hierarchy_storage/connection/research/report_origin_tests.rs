use super::*;

fn other_run() -> Vec<Row> {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let mut request = registry["request"].clone();
    let mut identity = prefix["reportAssumption"]["source"]["reportIdentity"].clone();
    identity["runId"] = json!("other-run");
    request["stream"]["runId"] = identity["runId"].clone();
    let report = &mut request["report"];
    report["runId"] = identity["runId"].clone();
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
    assert!(example(vec![], |_| {}).read(&mut Budget::new()).is_some());
    for row in other_run() {
        let e = with_proofs(vec![], |seq, m| {
            if seq == 11 {
                m["changes"].as_array_mut().unwrap().push(insert(
                    &json!({"table":row.table,"key":row.key,"value":row.committed}),
                ));
            }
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

fn add_prepared(e: &mut Example, row: Row) {
    let p = &mut e.local.p;
    let rows = &mut p.inventory.as_mut().unwrap().retained;
    p.retained_usage.as_mut().unwrap().report.workspace += retained_tests::size(&row);
    rows.index[0].entries.push(retained_tests::entry(&row));
    rows.index[1].offset += 1;
    rows.rows[0].entries.push(row);
    rows.rows[1].offset += 1;
}

#[test]
fn report_links_are_complete_at_the_same_header_even_for_an_empty_family() {
    for table in ["objects", "report_heads", "report_receipts"] {
        let mut e = example(vec![], |_| {});
        let mut probe = e.report_links.remove(table).unwrap();
        assert!(e.read(&mut Budget::new()).is_none());
        probe[0].view.predecessor = e.after.predecessor.clone();
        e.report_links.insert(table, probe);
        assert!(e.read(&mut Budget::new()).is_none());

        let mut e = example(other_run(), |_| {});
        assert!(e.read(&mut Budget::new()).is_some());
        let mut pages = e.report_links.remove(table).unwrap();
        let (key, link) = pages[0].entries[0].clone();
        let view = &pages[0].view;
        let mut forged = link.clone();
        forged["changeDigest"] = json!("b".repeat(64));
        let mut foreign = link.clone();
        foreign["storageEpoch"] = json!("d".repeat(64));
        for wrong in [
            capture(view, vec![(key.clone(), forged)]),
            capture(view, vec![(key.clone(), foreign)]),
            capture(view, vec![]),
            capture(
                view,
                vec![(key.clone(), link.clone()), (key.clone(), link.clone())],
            ),
            capture(view, vec![(key.clone(), e.after.predecessor.clone())]),
            capture(
                view,
                vec![(key.clone(), e.local.p.reservation_commit.clone())],
            ),
        ] {
            e.report_links.insert(table, wrong);
            assert!(e.read(&mut Budget::new()).is_none(), "{table}");
        }
        pages[1].offset = 0;
        e.report_links.insert(table, pages);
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

#[test]
fn linked_reports_require_their_own_proof_but_not_every_predecessor() {
    // Only the report keys name commit 10. H links to 10, whose predecessor
    // is the original preparation at 9. Proof 9 is outside this projection.
    let prev = packet(|_, _| {}).p.commit;
    let effects = other_run().iter().map(insertion_of).collect::<Vec<_>>();
    let manifest = json!({"schemaVersion":7,"workspaceId":"workspace-1",
        "storageEpoch":prev["storageEpoch"],"commitSequence":"10","predecessor":prev,
        "commandKind":"test-only","claim":null,"changes":effects});
    let link = json!({"storageEpoch":prev["storageEpoch"],"commitSequence":"10",
        "changeDigest":domain(CHANGE_DOMAIN, &manifest).unwrap()});
    let mut e = with_proofs(other_run(), |seq, m| {
        if seq == 11 {
            m["predecessor"] = link.clone();
            m["changes"]
                .as_array_mut()
                .unwrap()
                .retain(|c| !effects.contains(c));
        }
    });
    assert!(e.local.verify().is_some());
    for pages in e.report_links.values_mut() {
        pages[0].entries[0].1 = link.clone();
    }
    assert!(e.read(&mut Budget::new()).is_none());
    e.local.proofs.insert(10, canonical(&manifest).unwrap());
    assert!(e.read(&mut Budget::new()).is_some());
    let pages = e.report_links.get_mut("report_heads").unwrap();
    pages[0].entries[0].1 = e.before.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn preparation_must_keep_an_earlier_proven_report_intact() {
    let effects = other_run().iter().map(insertion_of).collect::<Vec<_>>();
    for replace in [false, true] {
        let mut e = with_proofs(other_run(), |seq, m| {
            let changes = m["changes"].as_array_mut().unwrap();
            if seq == 6 {
                changes.extend(effects.clone());
            }
            if seq == 11 {
                changes.retain(|c| !effects.contains(c));
            }
        });
        for pages in e.report_links.values_mut() {
            pages[0].entries[0].1 = e.local.p.reservation_commit.clone();
        }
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
fn a_prepared_head_can_advance_but_cannot_be_inserted_again() {
    for table in ["objects", "report_heads", "report_receipts"] {
        for replace in [false, true] {
            // Isolate a single row commitment. Only a compact head has a
            // valid transition to a new value under the same key.
            let select = || other_run().into_iter().find(|r| r.table == table).unwrap();
            let old = select();
            let mut new = select();
            match table {
                "objects" => new.committed["digest"] = json!("a".repeat(64)),
                "report_receipts" => new.committed["requestDigest"] = json!("a".repeat(64)),
                _ => {
                    new.committed["head"]["reportVersion"] = json!(2);
                    new.committed["head"]["contentDigest"] = json!("a".repeat(64));
                }
            }
            let digest = insertion_of(&old)["afterDigest"].take();
            let mut e = with_proofs(vec![new], |seq, m| {
                if seq == 11 && replace {
                    let effect = m["changes"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|c| c["table"] == table)
                        .unwrap();
                    effect["beforeDigest"] = digest.clone();
                }
            });
            add_prepared(&mut e, old);
            assert!(e.local.verify().is_some());
            assert_eq!(
                e.read(&mut Budget::new()).is_some(),
                replace && table == "report_heads",
                "{table} {replace}"
            );
        }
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
        e.local.proofs.insert(13, later);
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
        let mut e = with_proofs(vec![row], |seq, m| {
            if seq == 11 {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|c| c != &effect);
            }
        });
        // Commit 11 still proves the other rows. Pointing to it is insufficient.
        assert!(e.local.verify().is_some());
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "{table} missing effect"
        );
        let view = &e.retained.rows[0].view;
        e.report_links.insert(table, capture(view, vec![]));
        assert!(e.read(&mut Budget::new()).is_none(), "{table} unlinked");

        // Conversely the link and its proof cannot substitute for retention.
        let mut missing = with_proofs(vec![], |seq, m| {
            if seq == 11 {
                m["changes"].as_array_mut().unwrap().push(effect.clone());
            }
        });
        let view = &missing.retained.rows[0].view;
        missing.report_links.insert(
            table,
            capture(
                view,
                vec![(effect["key"].clone(), view.predecessor.clone())],
            ),
        );
        assert!(
            missing.read(&mut Budget::new()).is_none(),
            "{table} missing row"
        );
    }
}
