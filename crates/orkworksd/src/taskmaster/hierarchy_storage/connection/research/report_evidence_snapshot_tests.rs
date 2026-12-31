//! Keep each logical projection and its direct proofs fixed while changing SQLite.
use super::super::super::super::insert as insertion_of;
use super::*;

fn two_revisions() -> Example {
    custody::citations::cited(|_| {})
}

fn replace(db: &Connection, table: &str, key: &Value, alter: impl FnOnce(&mut Value)) {
    let key = canonical(key).unwrap();
    let select = format!("SELECT value FROM {table} WHERE key = ?1");
    let bytes: Vec<u8> = db.query_row(&select, [&key], |row| row.get(0)).unwrap();
    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
    alter(&mut value);
    let link = &value["lastCommit"];
    let seq = link["commitSequence"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert_eq!(
        db.execute(
            &format!("UPDATE {table} SET value=?1, last_commit=?2, sequence=?3 WHERE key=?4"),
            (
                canonical(&value).unwrap(),
                canonical(link).unwrap(),
                seq,
                key
            )
        )
        .unwrap(),
        1
    );
}

#[test]
fn even_an_uncited_source_needs_its_physical_report_link() {
    let e = custody::historical(|_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    assert_eq!(db.execute("DELETE FROM dependencies", []).unwrap(), 1);
    assert!(!accepted(&e, &mut db));
}

#[test]
fn retaining_the_newest_citation_does_not_cover_an_earlier_revision() {
    let e = two_revisions();
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let older = &e.custody.forward[0].entries[1];
    assert_eq!(
        older["consumer"]["key"]["identity"]["evaluationRevision"],
        1
    );
    assert_eq!(
        db.execute(
            "DELETE FROM dependencies WHERE key=?1",
            [canonical(older).unwrap()]
        )
        .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn identical_keys_cannot_hide_changed_source_or_evaluation_bodies() {
    let e = two_revisions();
    for edge in &e.custody.forward[0].entries {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        let key = &edge["consumer"]["key"];
        replace(&db, "objects", key, |v| {
            let digest = &mut v["body"][if key["kind"] == "assignment-evaluation" {
                "resultDigest"
            } else {
                "contentDigest"
            }];
            let original = digest.as_str().unwrap();
            assert_eq!(original.len(), 64);
            *digest = json!(if original.starts_with('a') { "b" } else { "a" }.repeat(64));
        });
        assert!(!accepted(&e, &mut db), "{key}");
    }
}

#[test]
fn a_valid_but_unrelated_commit_cannot_replace_the_insertion() {
    let e = two_revisions();
    let edge = &e.custody.forward[0].entries[1];
    for (table, key) in [
        ("objects", &edge["consumer"]["key"]),
        ("dependencies", edge),
    ] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        replace(&db, table, key, |v| {
            v["lastCommit"] = e.local.p.reservation_commit.clone();
        });
        assert!(!accepted(&e, &mut db), "{table}");
    }
}

#[test]
fn unclaimed_edges_cannot_hide_in_an_empty_range() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let edge = &two_revisions().custody.forward[0].entries[1];
    let h = &e.before.predecessor;
    insert(
        &db,
        "dependencies",
        &canonical(edge).unwrap(),
        &canonical(&json!({"lastCommit":h})).unwrap(),
        h,
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn empty_dependency_projections_still_require_the_main_table() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    db.execute_batch(
        "ALTER TABLE dependencies RENAME TO actual;
        CREATE VIEW dependencies AS SELECT * FROM actual WHERE 0",
    )
    .unwrap();
    assert!(!accepted(&e, &mut db));
}

fn at_ten(rows: Vec<Row>, before: &[Value], at_h: &[Value]) -> (Example, Value) {
    let prev = packet(|_, _| {}).p.commit;
    let manifest = json!({"schemaVersion":7, "workspaceId":"workspace-1",
        "storageEpoch":prev["storageEpoch"], "commitSequence":"10", "predecessor":prev,
        "commandKind":"test-only", "claim":null, "changes":before});
    let link = json!({"storageEpoch":prev["storageEpoch"], "commitSequence":"10",
        "changeDigest":domain(CHANGE_DOMAIN, &manifest).unwrap()});
    let mut e = with_proofs(rows, |seq, m| {
        if seq == 11 {
            m["predecessor"] = link.clone();
            m["changes"].as_array_mut().unwrap().extend_from_slice(at_h);
        }
    });
    e.local.proofs.insert(10, canonical(&manifest).unwrap());
    (e, link)
}

fn output_source() -> Row {
    let e = two_revisions();
    let row = e.retained.rows[0]
        .entries
        .iter()
        .find(|r| r.key["kind"] == "assignment-evaluation")
        .unwrap();
    custody::citations::output(&row.committed["body"])
}

fn effect(row: &Row) -> Value {
    insertion_of(&json!({"table":row.table, "key":row.key, "value":row.committed}))
}

#[test]
fn an_independent_source_requires_its_own_direct_proof_in_both_places() {
    let row = output_source();
    let key = row.key.clone();
    let change = effect(&row);
    let (mut e, link) = at_ten(vec![row], &[change], &[]);
    let mut db = snapshot(&e);
    replace(&db, "objects", &key, |v| v["lastCommit"] = link);
    assert!(accepted(&e, &mut db));
    let proof = e.local.proofs.remove(&10).unwrap();
    assert!(!accepted(&e, &mut db));
    e.local.proofs.insert(10, proof);
    assert!(accepted(&e, &mut db));
    assert_eq!(
        db.execute("DELETE FROM commit_proof WHERE sequence=10", [])
            .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_known_write_cannot_disappear_from_both_storage_and_the_inventory() {
    let change = effect(&output_source());
    let e = with_proofs(vec![], |seq, m| {
        if seq == 11 {
            m["changes"].as_array_mut().unwrap().push(change.clone());
        }
    });
    assert!(e.local.verify().is_some());
    assert!(!accepted(&e, &mut snapshot(&e)));
}

#[test]
fn custody_cannot_precede_the_report_or_be_added_after_the_source() {
    for split in [true, false] {
        let prior = custody::historical(|_| {});
        let edge = prior.custody.forward[0].entries[0].clone();
        let source = &edge["consumer"]["key"];
        let rows: Vec<_> = prior
            .retained
            .rows
            .into_iter()
            .flat_map(|p| p.entries)
            .filter(|r| {
                matches!(
                    r.table,
                    "objects" | "report_heads" | "report_receipts" | "run_states"
                )
            })
            .collect();
        let mut early = vec![effect(&rows[0])];
        let mut late = vec![];
        let link_change = insertion_of(&json!({"table":"dependencies", "key":edge, "value":{}}));
        if split {
            late.push(link_change);
        } else {
            early.insert(0, link_change);
        }
        // All individual commitments are correct. The source is at 10,
        // its dependency at 10 or 11, and the target report only at 11.
        let (mut e, link) = at_ten(rows, &early, &late);
        let view = &e.retained.rows[0].view;
        e.custody.forward = capture(view, vec![edge.clone()]);
        e.custody.reverse = capture(view, vec![edge.clone()]);
        let mut db = snapshot(&e);
        replace(&db, "objects", source, |v| v["lastCommit"] = link.clone());
        if !split {
            replace(&db, "dependencies", &edge, |v| v["lastCommit"] = link);
        }
        assert!(!accepted(&e, &mut db), "split={split}");
    }
}

#[test]
fn a_source_can_protect_an_earlier_report_but_its_link_cannot_lag() {
    for delayed in [false, true] {
        let prior = custody::historical(|_| {});
        let edge = prior.custody.forward[0].entries[0].clone();
        let key = &edge["consumer"]["key"];
        let rows: Vec<_> = prior
            .retained
            .rows
            .into_iter()
            .flat_map(|p| p.entries)
            .filter(|r| r.key == *key || r.table == "run_states")
            .collect();
        let source = effect(&rows[0]);
        let mut effects = vec![];
        let mut at_h = vec![insertion_of(
            &json!({"table":"dependencies","key":edge,"value":{}}),
        )];
        if delayed {
            effects.push(source);
        } else {
            at_h.push(source);
        }
        let (mut e, ten) = origins::report_at_ten(rows, effects, &at_h);
        e.local.proofs.insert(10, canonical(&ten).unwrap());
        let view = &e.retained.rows[0].view;
        e.custody.forward = capture(view, vec![edge.clone()]);
        e.custody.reverse = capture(view, vec![edge.clone()]);
        let mut db = snapshot(&e);
        if delayed {
            let link = json!({"storageEpoch":ten["storageEpoch"],"commitSequence":"10",
                "changeDigest":domain(CHANGE_DOMAIN, &ten).unwrap()});
            replace(&db, "objects", key, |v| v["lastCommit"] = link);
        }
        assert_eq!(accepted(&e, &mut db), !delayed);
    }
}

#[test]
fn canonical_evidence_values_and_both_link_columns_are_required() {
    let e = custody::historical(|_| {});
    let edge = &e.custody.forward[0].entries[0];
    for (table, key) in [
        ("objects", &edge["consumer"]["key"]),
        ("dependencies", edge),
    ] {
        for set in [
            "value=CAST(value AS TEXT)",
            "value=CAST(value || x'20' AS BLOB)",
            "sequence=sequence+1",
            "sequence=CAST(sequence AS BLOB)",
            "last_commit=zeroblob(length(last_commit))",
            "last_commit=CAST(last_commit AS TEXT)",
        ] {
            let mut db = snapshot(&e);
            let sql = format!("UPDATE {table} SET {set} WHERE key=?1");
            assert_eq!(db.execute(&sql, [canonical(key).unwrap()]).unwrap(), 1);
            assert!(!accepted(&e, &mut db), "{sql}");
        }
    }
    let mut db = snapshot(&e);
    replace(&db, "dependencies", edge, |v| v["other"] = json!(false));
    assert!(!accepted(&e, &mut db));
}

#[test]
fn another_dependency_purpose_cannot_disguise_a_report_consumer() {
    let e = custody::historical(|_| {});
    let h = &e.before.predecessor;
    let mut key = e.custody.forward[0].entries[0].clone();
    key["purpose"] = json!("review-input");
    for change in ["report", "malformed", "unknown", "unrelated"] {
        let mut db = snapshot(&e);
        let mut other = key.clone();
        if change != "report" {
            other["consumer"]["key"]["kind"] = json!("child-review-input");
            other["target"]["key"]["kind"] = json!("assignment-result");
        }
        if change == "malformed" {
            other["target"].as_object_mut().unwrap().remove("digest");
        } else if change == "unknown" {
            other["purpose"] = json!("unknown");
        }
        insert(
            &db,
            "dependencies",
            &canonical(&other).unwrap(),
            &canonical(&json!({"lastCommit":h})).unwrap(),
            h,
        );
        assert_eq!(accepted(&e, &mut db), change == "unrelated", "{change}");
    }
}
