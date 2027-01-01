//! Physical before-images and direct proof records can disagree with
//! the supplied accounting packet. Exercise each side independently.
use super::super::super::super::insert as insertion_of;
use super::*;

fn proof(db: &Connection, seq: u64, bytes: &[u8]) {
    let manifest = serde_json::from_slice(bytes).unwrap();
    db.execute(
        "INSERT INTO commit_proof VALUES (?1, ?2, ?3)",
        (
            i64::try_from(seq).unwrap(),
            bytes,
            domain(CHANGE_DOMAIN, &manifest).unwrap(),
        ),
    )
    .unwrap();
}

pub(super) fn seed(db: &Connection, e: &Example, h: &Value) {
    for (key, (seq, body)) in &e.drafts.balances {
        let mut value = body.clone();
        value["lastCommit"] = e.proof_link(*seq);
        insert(
            db,
            "quota_usage",
            &canonical(key).unwrap(),
            &canonical(&value).unwrap(),
            h,
        );
    }
    for (key, value) in &e.origins {
        insert(
            db,
            "quota_usage",
            &canonical(key).unwrap(),
            &canonical(value).unwrap(),
            h,
        );
    }
    let through = h["commitSequence"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    if !e.initializer.is_empty() {
        proof(db, 1, &e.initializer);
    }
    for (&seq, bytes) in &e.roots {
        proof(db, seq, bytes);
    }
    for (&seq, bytes) in e.local.proofs.range(..=through) {
        proof(db, seq, bytes);
    }
}

#[test]
fn all_four_ledger_keys_are_required_even_for_a_zero_balance() {
    let e = example(vec![], |_| {});
    assert_eq!(e.origins.len(), 4);
    for (key, _) in &e.origins {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        assert_eq!(
            db.execute(
                "DELETE FROM quota_usage WHERE key = ?1",
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "{key}");
    }
}

#[test]
fn the_same_total_cannot_stand_in_for_the_original_commit_link() {
    let e = example(origins::other_run(), |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let (key, value) = &e.origins[0];
    let mut other = value.clone();
    other["lastCommit"]["changeDigest"] = json!("f".repeat(64));
    assert_ne!(&other, value);
    assert_eq!(
        db.execute(
            "UPDATE quota_usage SET value = ?2, last_commit = ?3 WHERE key = ?1",
            (
                canonical(key).unwrap(),
                canonical(&other).unwrap(),
                canonical(&other["lastCommit"]).unwrap()
            ),
        )
        .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn every_required_direct_proof_through_h_must_be_in_storage() {
    let e = example(vec![], |_| {});
    for seq in [
        1,
        DRAFT,
        ADMIT,
        START,
        PLAN,
        RESERVE,
        ATTACH,
        SPAWN_INTENT,
        H,
    ] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        assert_eq!(
            db.execute("DELETE FROM commit_proof WHERE sequence = ?1", [seq as i64])
                .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "missing proof {seq}");
    }
}

#[test]
fn a_resealed_physical_manifest_cannot_replace_a_supplied_proof() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let original = &e.local.proofs[&PLAN];
    let mut forged: Value = serde_json::from_slice(original).unwrap();
    forged["commandKind"] = json!("peer-only");
    let bytes = canonical(&forged).unwrap();
    assert_eq!(bytes.len(), original.len());
    assert_ne!(&bytes, original);
    assert_eq!(
        db.execute(
            "UPDATE commit_proof SET body = ?1, change_digest = ?2 WHERE sequence = ?3",
            (bytes, domain(CHANGE_DOMAIN, &forged).unwrap(), PLAN as i64),
        )
        .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn publication_and_later_proofs_cannot_already_exist_in_the_before_image() {
    let mut e = example(vec![], |_| {});
    let later = reassess(&mut e.local);
    e.local.proofs.insert(LATER, later);
    for seq in [PUBLISH, LATER] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        proof(&db, seq, &e.local.proofs[&seq]);
        assert!(!accepted(&e, &mut db), "future proof {seq}");
    }
}

#[test]
fn every_initializer_counter_survives_even_if_never_written_again() {
    let e = example(vec![], |_| {});
    let manifest: Value = serde_json::from_slice(&e.initializer).unwrap();
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let keys: Vec<_> = manifest["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["table"] == "quota_usage")
        .map(|c| &c["key"])
        .collect();
    assert_eq!(keys.len(), 14);
    for key in keys {
        let h = db.transaction().unwrap();
        assert_eq!(
            h.execute(
                "DELETE FROM main.quota_usage WHERE key=?1",
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(e.read_at(&h, &mut Budget::new()).is_none(), "missing {key}");
    }
    assert!(accepted(&e, &mut db));
}

fn unexpected_keys() -> [Value; 4] {
    let workspace = json!({"kind":"workspace","workspaceId":"workspace-1"});
    [
        json!({"owner":workspace,"resource":"summary-pending-counts"}),
        json!({"owner":{"kind":"workspace","workspaceId":"other"},"resource":"report-retained-bytes"}),
        json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},"resource":"summary-row-count"}),
        json!({"owner":{"kind":"unknown"},"resource":"assignment-record-bytes"}),
    ]
}

#[test]
fn identical_extra_counters_in_both_snapshots_cannot_escape_the_owner_check() {
    let e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut after = stored::published(&e);
    let value = json!({"used":"0","reserved":"0","lastCommit":e.proof_link(1)});
    assert!(stored::check(
        &e,
        &before.transaction().unwrap(),
        &after.transaction().unwrap(),
        &mut Budget::new()
    )
    .is_some());
    for key in unexpected_keys() {
        let h = before.transaction().unwrap();
        let c = after.transaction().unwrap();
        for db in [&h, &c] {
            insert(
                db,
                "quota_usage",
                &canonical(&key).unwrap(),
                &canonical(&value).unwrap(),
                &e.before.predecessor,
            );
        }
        assert!(
            stored::check(&e, &h, &c, &mut Budget::new()).is_none(),
            "unexpected {key}"
        );
    }
}

#[test]
fn a_direct_proof_cannot_add_a_counter_that_both_snapshots_omit() {
    let mut keys = unexpected_keys().to_vec();
    keys.push(json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},"resource":"report-retained-bytes"}));
    assert!(after_start(|_| {}).read(&mut Budget::new()).is_some());
    for key in keys {
        let extra = insertion_of(
            &json!({"table":"quota_usage","key":key,"value":{"used":"0","reserved":"0"}}),
        );
        let e = after_start(|m| m["changes"].as_array_mut().unwrap().push(extra.clone()));
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "unowned {key}");
    }
}

#[test]
fn a_resealed_pending_balance_needs_actual_pending_material() {
    let key = json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},"resource":"summary-pending-count"});
    let body = json!({"used":"1","reserved":"0"});
    let effect =
        |value: &Value| insertion_of(&json!({"table":"quota_usage","key":key,"value":value}));
    let mut change = effect(&body);
    change["beforeDigest"] = effect(&json!({"used":"0","reserved":"0"}))["afterDigest"].take();
    let mut e = after_start(|m| m["changes"].as_array_mut().unwrap().push(change.clone()));
    assert!(e
        .admissions
        .stored
        .insert(("quota_usage", key), (H, body))
        .is_some());
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn empty_temporary_tables_do_not_replace_main() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    db.execute_batch(
        "CREATE TEMP TABLE quota_usage AS SELECT * FROM main.quota_usage WHERE 0;
         CREATE TEMP TABLE commit_proof AS SELECT * FROM main.commit_proof WHERE 0;",
    )
    .unwrap();
    assert!(accepted(&e, &mut db));
}

#[test]
fn physical_types_and_redundant_columns_cannot_disagree() {
    let e = example(vec![], |_| {});
    for sql in [
        "UPDATE quota_usage SET key = CAST(key AS TEXT)",
        "UPDATE quota_usage SET value = CAST(value AS TEXT)",
        r#"UPDATE quota_usage SET value = CAST(replace(CAST(value AS TEXT), '"reserved":"0"', '"reserved":"1"') AS BLOB)"#,
        "UPDATE quota_usage SET sequence = sequence + 1",
        "UPDATE quota_usage SET last_commit = zeroblob(length(last_commit))",
        "UPDATE commit_proof SET body = CAST(body AS TEXT) WHERE sequence = 2",
        "UPDATE commit_proof SET body = CAST(replace(CAST(body AS TEXT), 'test-only', 'peer-only') AS BLOB) WHERE sequence = 4",
        "UPDATE commit_proof SET body = zeroblob(2097153) WHERE sequence = 4",
        "UPDATE commit_proof SET change_digest = CAST(change_digest AS BLOB) WHERE sequence = 12",
        "UPDATE commit_proof SET change_digest = lower(hex(zeroblob(32))) WHERE sequence = (SELECT max(sequence) FROM commit_proof)",
        "UPDATE commit_proof SET body = CAST(body || x'20' AS BLOB) WHERE sequence = 4",
    ] {
        let mut db = snapshot(&e);
        assert!(db.execute(sql, []).unwrap() > 0);
        assert!(!accepted(&e, &mut db), "{sql}");
    }
}

#[test]
fn neither_a_view_nor_a_temporary_copy_can_supply_the_missing_rows() {
    let e = example(vec![], |_| {});
    for sql in [
        "ALTER TABLE quota_usage RENAME TO other;
         CREATE VIEW quota_usage AS SELECT * FROM other",
        "ALTER TABLE commit_proof RENAME TO other;
         CREATE VIEW commit_proof AS SELECT * FROM other",
        "CREATE TEMP TABLE quota_usage AS SELECT * FROM main.quota_usage;
         DELETE FROM main.quota_usage",
        "CREATE TEMP TABLE commit_proof AS SELECT * FROM main.commit_proof;
         DELETE FROM main.commit_proof WHERE sequence = (SELECT max(sequence) FROM main.commit_proof)",
    ] {
        let mut db = snapshot(&e);
        db.execute_batch(sql).unwrap();
        assert!(!accepted(&e, &mut db), "{sql}");
    }
}
