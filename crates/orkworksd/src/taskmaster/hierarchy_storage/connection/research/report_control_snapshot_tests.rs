//! Keep the checked publication packet fixed and vary only the owner's
//! original control tables. The packet can also contain post-H history.
use super::super::super::super::insert as insertion_of;
use super::*;

pub(super) const TABLES: [&str; 10] = [
    "research_lifecycle_state",
    "research_collections",
    "research_expectations",
    "research_run_controls",
    "research_control_inputs",
    "research_runtime_attachments",
    "research_plan_controls",
    "research_task_controls",
    "research_launch_controls",
    "research_session_states",
];

// Include the four live controls of the active plan and child. Neither the new child
// input nor any later parent decision was present in the database at H.
fn originals(e: &Example) -> [&Value; 11] {
    let p = &e.local;
    [
        &p.consumers.collections[0].entries[0],
        &p.consumers.expectations[0].entries[0],
        &p.rows["run"],
        &p.rows["assessment"],
        &p.history.runtimes[0].entries[0],
        &p.history.runtimes[0].entries[1],
        &e.selector,
        &e.owners[0].1,
        &e.owners[1].1,
        &e.owners[2].1,
        &e.owners[3].1,
    ]
}

fn put(db: &Connection, row: &Value) {
    insert(
        db,
        row["table"].as_str().unwrap(),
        &canonical(&row["key"]).unwrap(),
        &canonical(&row["value"]).unwrap(),
        &Value::Null,
    );
}

pub(super) fn seed(db: &Connection, e: &Example) {
    for row in originals(e) {
        put(db, row);
    }
}

fn remove(db: &Connection, row: &Value) {
    let table = row["table"].as_str().unwrap();
    assert!(TABLES.contains(&table));
    assert_eq!(
        db.execute(
            &format!("DELETE FROM {table} WHERE key = ?1"),
            [canonical(&row["key"]).unwrap()],
        )
        .unwrap(),
        1
    );
}

#[test]
fn the_original_controls_must_exist_even_if_the_proofs_and_totals_agree() {
    let e = example(vec![], |_| {});
    for row in originals(&e) {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        remove(&db, row);
        assert!(!accepted(&e, &mut db), "missing {}", row["table"]);
    }
}

#[test]
fn a_replacement_with_the_same_key_and_link_cannot_change_the_body() {
    let e = example(vec![], |_| {});
    for row in originals(&e) {
        let mut db = snapshot(&e);
        let mut other = row.clone();
        other["value"]["body"]["schemaVersion"] = json!(2);
        assert_ne!(&other, row);
        remove(&db, row);
        put(&db, &other);
        assert!(!accepted(&e, &mut db), "changed {}", row["table"]);
    }
}

#[test]
fn a_real_commit_with_the_wrong_origin_cannot_replace_the_original_link() {
    let e = example(vec![], |_| {});
    let rows = originals(&e);
    for row in rows {
        let mut db = snapshot(&e);
        let mut other = row.clone();
        let prior = rows
            .iter()
            .find(|r| r["value"]["lastCommit"] != row["value"]["lastCommit"])
            .unwrap();
        other["value"]["lastCommit"] = prior["value"]["lastCommit"].clone();
        remove(&db, row);
        put(&db, &other);
        assert!(!accepted(&e, &mut db), "wrong origin for {}", row["table"]);
    }
}

#[test]
fn the_workspace_scan_rejects_an_extra_physical_control_in_each_family() {
    let e = example(vec![], |_| {});
    for mut row in originals(&e).map(Clone::clone) {
        let mut db = snapshot(&e);
        row["key"]["runId"] = json!("missing-run");
        put(&db, &row);
        assert!(!accepted(&e, &mut db), "extra {}", row["table"]);
    }
}

#[test]
fn neither_the_publication_nor_a_later_assessment_belongs_in_the_snapshot() {
    let mut e = example(vec![], |_| {});
    let later = reassess(&mut e.local);
    e.local.proofs.insert(LATER, later);
    assert_eq!(e.local.history.inputs[0].entries.len(), 3);
    for row in &e.local.history.inputs[0].entries[1..] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        put(&db, row);
        assert!(
            !accepted(&e, &mut db),
            "unexpected input {}",
            row["key"]["inputRevision"]
        );
    }
}

fn peer_collection() -> (Row, Value) {
    collection_for(custody::owners::PEER)
}

fn collection_for(run: &str) -> (Row, Value) {
    let seed = example(vec![], |_| {});
    let mut peer = originals(&seed)[0].clone();
    peer["key"]["runId"] = json!(run);
    peer["value"]["body"]["runId"] = json!(run);
    peer["value"]["body"]["task"]["runId"] = json!(run);
    (peer_row("research_collections", &peer), peer)
}

fn peer_row(table: &'static str, peer: &Value) -> Row {
    let mut committed = peer["value"].clone();
    committed.as_object_mut().unwrap().remove("lastCommit");
    Row {
        table,
        key: peer["key"].clone(),
        run: json!({"workspaceId":peer["key"]["workspaceId"], "runId":peer["key"]["runId"]}),
        committed,
    }
}

#[test]
fn a_workspace_control_total_cannot_cover_an_unadmitted_run() {
    let (row, mut peer) = collection_for("peer");
    let e = with_peer_change(vec![row], insertion_of(&peer));
    peer["value"]["lastCommit"] = e.before.predecessor.clone();
    let mut db = snapshot(&e);
    put(&db, &peer);
    assert!(e.local.verify().is_some());
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_admitted_peer_must_pay_for_its_own_collection() {
    let key = json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},
        "resource":"child-control-retained-bytes"});
    let (row, mut peer) = peer_collection();
    let extra = retained_tests::size(&row);
    let mut e = with_proofs(vec![row], |seq, m| {
        if seq == H {
            let changes = m["changes"].as_array_mut().unwrap();
            let count = changes.len();
            changes.retain(|c| c["key"] != key);
            assert_eq!(changes.len() + 1, count);
            changes.push(insertion_of(&peer));
        }
    });
    let (at, body) = e.admissions.stored.get_mut(&("quota_usage", key)).unwrap();
    assert_eq!(*at, H);
    *at = PEER_START;
    let charged = body["used"].as_str().unwrap().parse::<u64>().unwrap();
    body["used"] = json!((charged - extra).to_string());
    peer["value"]["lastCommit"] = e.before.predecessor.clone();
    let mut db = snapshot(&e);
    put(&db, &peer);
    assert!(e.local.verify().is_some());
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_peer_collection_must_match_its_workspace_charge_and_snapshot() {
    let (row, mut peer) = peer_collection();
    let e = example(vec![row], |_| {});
    assert!(e.before.control.workspace > e.before.control.run);
    let mut db = snapshot(&e);
    assert!(!accepted(&e, &mut db));
    // The intervening command is outside this projection. Its link is
    // nevertheless known from the header proof at H.
    let prior: Value = serde_json::from_slice(&e.roots[&H]).unwrap();
    peer["value"]["lastCommit"] = prior["predecessor"].clone();
    assert_eq!(
        peer["value"]["lastCommit"]["commitSequence"],
        PRIOR.to_string()
    );
    put(&db, &peer);
    assert!(accepted(&e, &mut db));
    for (path, replacement) in [
        ("/body/collectionVersion", json!(99)),
        ("/lastCommit/storageEpoch", json!("b".repeat(64))),
        ("/lastCommit/changeDigest", json!("a".repeat(64))),
        (
            "/lastCommit/commitSequence",
            json!((RESERVE + 2).to_string()),
        ),
        ("/lastCommit/commitSequence", json!("2")),
        ("/lastCommit/commitSequence", json!(PUBLISH.to_string())),
        // A real proof whose changes omit this collection.
        ("/lastCommit", e.before.predecessor.clone()),
    ] {
        let mut other = peer.clone();
        *other["value"].pointer_mut(path).unwrap() = replacement;
        remove(&db, &peer);
        put(&db, &other);
        assert!(
            !accepted(&e, &mut db),
            "changed {path} to {}",
            other["value"].pointer(path).unwrap()
        );
    }
}

fn with_peer_change(rows: Vec<Row>, change: Value) -> Example {
    with_proofs(rows, |seq, manifest| {
        if seq == H {
            manifest["changes"]
                .as_array_mut()
                .unwrap()
                .push(change.clone());
        }
    })
}

#[test]
fn a_proven_peer_write_cannot_disappear_from_both_storage_and_the_inventory() {
    let (_, peer) = peer_collection();
    let e = after_start(|m| {
        m["changes"]
            .as_array_mut()
            .unwrap()
            .push(insertion_of(&peer))
    });
    let mut db = snapshot(&e);
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_proven_peer_runtime_must_be_an_insertion() {
    for replace in [false, true] {
        let e = with_proofs(origins::other_run(), |seq, manifest| {
            if seq == PEER_START {
                let change = manifest["changes"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["table"] == "research_runtime_attachments")
                    .unwrap();
                assert_eq!(change["key"]["runId"], custody::owners::PEER);
                if replace {
                    change["beforeDigest"] = json!("a".repeat(64));
                }
            }
        });
        let mut db = snapshot(&e);
        assert_eq!(accepted(&e, &mut db), !replace);
    }
}

#[test]
fn a_visible_peer_change_must_match_its_origin_and_committed_value() {
    for wrong_digest in [false, true] {
        let (row, mut peer) = peer_collection();
        let mut change = insertion_of(&peer);
        if wrong_digest {
            change["afterDigest"] = json!("e".repeat(64));
        }
        let e = with_peer_change(vec![row], change);
        peer["value"]["lastCommit"] = e.before.predecessor.clone();
        let mut db = snapshot(&e);
        put(&db, &peer);
        assert_eq!(accepted(&e, &mut db), !wrong_digest);

        // Even a valid earlier link cannot explain away the write at H.
        remove(&db, &peer);
        let prior: Value = serde_json::from_slice(&e.local.proofs[&PLAN]).unwrap();
        peer["value"]["lastCommit"] = prior["predecessor"].clone();
        put(&db, &peer);
        assert!(!accepted(&e, &mut db));
    }
}

#[test]
fn peer_writes_must_agree_across_consecutive_proofs() {
    // A gap after the peer report can hide a replacement, but never a second insertion.
    for (start, prior, valid) in [
        (PRIOR, "original", true),
        (PRIOR, "different", false),
        (PRIOR, "absent", false),
        (EARLY, "different", true),
        (EARLY, "absent", false),
    ] {
        let (_, mut peer) = peer_collection();
        peer["value"]["body"]["collectionVersion"] = json!(if start == EARLY { 3 } else { 2 });
        let row = peer_row("research_collections", &peer);
        let mut first = peer.clone();
        first["value"]["body"]["collectionVersion"] = json!(1);
        let insert = insertion_of(&first);
        let mut update = insertion_of(&peer);
        update["beforeDigest"] = match prior {
            "original" => insert["afterDigest"].clone(),
            "different" => json!("f".repeat(64)),
            _ => Value::Null,
        };
        let e = if start == PRIOR {
            let (mut e, manifest) = origins::report_before_h(vec![row], vec![insert], &[update]);
            e.local.proofs.insert(PRIOR, canonical(&manifest).unwrap());
            e
        } else {
            let mut rows = origins::other_run();
            rows.push(row);
            let mut e =
                origins::earlier_report(rows, vec![insert], |changes| changes.push(update.clone()));
            for report in origins::other_run() {
                origins::add_prepared(&mut e, report);
            }
            e
        };
        let mut db = snapshot(&e);
        peer["value"]["lastCommit"] = e.before.predecessor.clone();
        put(&db, &peer);
        assert_eq!(accepted(&e, &mut db), valid, "start {start}, prior {prior}");
    }
}

#[test]
fn control_values_are_canonical_blobs_with_two_matching_link_columns() {
    let e = example(vec![], |_| {});
    for update in [
        "key = CAST(key AS TEXT)",
        "value = CAST(value AS TEXT)",
        "value = CAST(value || x'20' AS BLOB)",
        "last_commit = CAST(last_commit AS TEXT)",
        "last_commit = zeroblob(length(last_commit))",
        "sequence = sequence + 1",
        "sequence = CAST(sequence AS BLOB)",
        "value = zeroblob(65537)",
    ] {
        let mut db = snapshot(&e);
        assert_eq!(
            db.execute(&format!("UPDATE research_control_inputs SET {update}"), [])
                .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "{update}");
    }
}

#[test]
fn physical_controls_require_real_main_tables() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    db.execute_batch("CREATE TEMP TABLE research_run_controls AS SELECT * FROM main.research_run_controls WHERE 0").unwrap();
    assert!(accepted(&e, &mut db));
    for ddl in [
        "DROP TABLE research_runtime_attachments",
        "ALTER TABLE research_collections RENAME TO other;
         CREATE VIEW research_collections AS SELECT * FROM other",
        "CREATE TEMP TABLE research_expectations AS SELECT * FROM main.research_expectations;
         DELETE FROM main.research_expectations",
    ] {
        let mut db = snapshot(&e);
        db.execute_batch(ddl).unwrap();
        assert!(!accepted(&e, &mut db), "{ddl}");
    }
}
