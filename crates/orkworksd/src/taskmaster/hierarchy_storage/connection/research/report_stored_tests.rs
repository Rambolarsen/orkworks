//! Compare the proposed report with a separate physical successor. Populate
//! the eleven rows from the component examples, never from the change list.
use super::*;
use rusqlite::Transaction;

pub(super) fn published(e: &Example) -> Connection {
    let db = snapshot(e);
    stage(&db, e);
    db
}

pub(super) fn stage(db: &Connection, e: &Example) {
    let c = &e.after.predecessor;
    let rows = &e.local.rows;
    let write = |table: &str, key: &Value, value: &Value, replace: bool| {
        let key = canonical(key).unwrap();
        if replace {
            assert_eq!(
                db.execute(&format!("DELETE FROM main.{table} WHERE key=?1"), [&key])
                    .unwrap(),
                1
            );
        }
        insert(db, table, &key, &canonical(value).unwrap(), c);
    };
    for (table, row) in [
        ("objects", &e.object),
        ("report_heads", &rows["registry"]["headRow"]),
        ("report_receipts", &rows["registry"]["receiptRow"]),
    ] {
        write(table, &row["key"], &row["value"], false);
    }
    for table in [
        "research_control_inputs",
        "research_run_controls",
        "research_collections",
        "research_expectations",
    ] {
        let row = &rows["after"][table];
        write(
            table,
            &row["key"],
            &row["value"],
            table != "research_control_inputs",
        );
    }
    for (key, old) in &e.origins {
        // Independent byte counts from the registry and membership vectors.
        let delta = match key["resource"].as_str().unwrap() {
            "report-retained-bytes" => REPORT_BYTES,
            "child-control-retained-bytes" => 708 + 3503,
            _ => unreachable!(),
        };
        let total = old["used"].as_str().unwrap().parse::<u64>().unwrap() + delta;
        write(
            "quota_usage",
            key,
            &json!({"used":total.to_string(),"reserved":"0","lastCommit":c}),
            true,
        );
    }
    db.execute(
        "INSERT INTO main.commit_proof VALUES (?1,?2,?3)",
        (
            i64::try_from(PUBLISH).unwrap(),
            &e.local.proofs[&PUBLISH],
            c["changeDigest"].as_str().unwrap(),
        ),
    )
    .unwrap();
    assert_eq!(
        db.execute(
            "UPDATE main.store_header SET latest=?1",
            [canonical(c).unwrap()]
        )
        .unwrap(),
        1
    );
}

pub(super) fn check(
    e: &Example,
    h: &Transaction<'_>,
    c: &Transaction<'_>,
    budget: &mut Budget,
) -> Option<Binding> {
    e.with_publication(|publication, local| publication.verify_stored(h, c, local, budget))
}

fn matches(e: &Example, h: &Transaction<'_>, db: &mut Connection) -> bool {
    let c = db.transaction().unwrap();
    check(e, h, &c, &mut Budget::new()).is_some()
}

// A proof in a gap need not be replayed. The first report and a later
// assessment still have no effect that can replace, add or remove it.
pub(super) fn extra_proof(db: &Connection, label: &str) {
    let at = SUBJECT_DRAFT;
    let mut prior = prior_predecessor();
    prior["commitSequence"] = json!((at - 1).to_string());
    let manifest = json!({"schemaVersion":7, "workspaceId":"workspace-1",
        "storageEpoch":prior["storageEpoch"],"commitSequence":at.to_string(),
        "predecessor":prior,"commandKind":label,"claim":null,"changes":[]});
    db.execute(
        "INSERT INTO main.commit_proof VALUES (?1,?2,?3)",
        (
            at as i64,
            canonical(&manifest).unwrap(),
            domain(CHANGE_DOMAIN, &manifest).unwrap(),
        ),
    )
    .unwrap();
}

#[test]
fn a_stored_report_cannot_change_an_unrelated_original_proof() {
    for later in [false, true] {
        let mut e = example(vec![], |_| {});
        let mut before = snapshot(&e);
        let mut db = published(&e);
        if later {
            retained::assess(&mut e, &db, |_| {});
        }
        for (old, new) in [
            (Some("other"), Some("other")),
            (None, Some("other")),
            (Some("other"), None),
            (Some("other"), Some("fresh")),
        ] {
            let h = before.transaction().unwrap();
            let current = db.transaction().unwrap();
            if let Some(label) = old {
                extra_proof(&h, label);
            }
            if let Some(label) = new {
                extra_proof(&current, label);
            }
            assert!(e.read_at(&h, &mut Budget::new()).is_some());
            let result = if later {
                retained::read(&e, &h, &current, &mut Budget::new())
            } else {
                check(&e, &h, &current, &mut Budget::new())
            };
            assert_eq!(
                result.is_some(),
                old == new,
                "at later header {later}, {old:?} to {new:?}"
            );
        }
    }
}

#[test]
fn identical_unrelated_proofs_must_still_have_a_valid_envelope() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut db = published(&e);
    for edit in [
        "sequence=0",
        "change_digest=CAST(change_digest AS BLOB)",
        "change_digest=lower(hex(zeroblob(32)))",
        "body=CAST(body AS TEXT)",
        "body=zeroblob(0)",
        "body=zeroblob(2097153)",
    ] {
        let h = prior.transaction().unwrap();
        let c = db.transaction().unwrap();
        for at in [&h, &c] {
            extra_proof(at, "other");
            assert_eq!(
                at.execute(
                    &format!("UPDATE main.commit_proof SET {edit} WHERE sequence=?1"),
                    [SUBJECT_DRAFT as i64],
                )
                .unwrap(),
                1
            );
        }
        assert!(e.read_at(&h, &mut Budget::new()).is_some());
        assert!(check(&e, &h, &c, &mut Budget::new()).is_none(), "{edit}");
    }
}

#[test]
fn every_stored_effect_must_match_the_independent_publication() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    assert!(matches(&e, &h, &mut db));
    let proof: Value = serde_json::from_slice(&e.local.proofs[&PUBLISH]).unwrap();
    assert_eq!(proof["changes"].as_array().unwrap().len(), 11);
    for change in proof["changes"].as_array().unwrap() {
        let table = change["table"].as_str().unwrap();
        let key = canonical(&change["key"]).unwrap();
        for sql in [
            format!("DELETE FROM main.{table} WHERE key=?1"),
            format!("UPDATE main.{table} SET value=x'7b7d' WHERE key=?1"),
            format!("UPDATE main.{table} SET sequence=sequence-1 WHERE key=?1"),
            format!("UPDATE main.{table} SET last_commit=x'7b7d' WHERE key=?1"),
        ] {
            let c = db.transaction().unwrap();
            assert_eq!(c.execute(&sql, [&key]).unwrap(), 1);
            assert!(check(&e, &h, &c, &mut Budget::new()).is_none(), "{sql}");
        }
    }
    assert!(matches(&e, &h, &mut db));
}

#[test]
fn the_header_and_required_direct_proofs_must_be_present_at_c() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    for sql in [
        "DELETE FROM store_header".into(),
        "UPDATE store_header SET storage_epoch='another'".into(),
        "UPDATE store_header SET workspace_id='elsewhere'".into(),
        format!("DELETE FROM commit_proof WHERE sequence={PUBLISH}"),
        format!("DELETE FROM commit_proof WHERE sequence={ATTACH}"),
        format!("UPDATE commit_proof SET body=x'7b7d' WHERE sequence={PUBLISH}"),
        format!("UPDATE commit_proof SET change_digest='other' WHERE sequence={PUBLISH}"),
        format!("INSERT INTO commit_proof VALUES ({LATER},x'7b7d','future')"),
    ] {
        let c = db.transaction().unwrap();
        assert_eq!(c.execute(&sql, []).unwrap(), 1, "{sql}");
        assert!(check(&e, &h, &c, &mut Budget::new()).is_none(), "{sql}");
    }
    assert!(matches(&e, &h, &mut db));
}

#[test]
fn an_unlisted_change_cannot_hide_behind_eleven_correct_rows() {
    let e = example(origins::other_run(), |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    db.execute_batch("PRAGMA reverse_unordered_selects=ON")
        .unwrap();
    assert!(matches(&e, &h, &mut db));
    for sql in [
        "DELETE FROM main.research_task_controls",
        "DELETE FROM main.report_receipts
         WHERE sequence < (SELECT max(sequence) FROM main.report_receipts)",
        "UPDATE main.research_runtime_attachments SET sequence=1",
        "INSERT INTO main.research_reviews SELECT * FROM main.objects",
        "INSERT INTO main.quota_usage SELECT * FROM main.objects",
        "CREATE TABLE main.unexpected AS SELECT * FROM main.objects",
        "DROP TABLE main.payloads",
        "DROP TABLE main.dependencies",
    ] {
        let c = db.transaction().unwrap();
        let affected = c.execute(sql, []).unwrap();
        if sql.starts_with("DELETE") || sql.starts_with("UPDATE") || sql.starts_with("INSERT") {
            assert!(affected > 0, "{sql}");
        }
        assert!(check(&e, &h, &c, &mut Budget::new()).is_none(), "{sql}");
    }
    assert!(matches(&e, &h, &mut db));
}

#[test]
fn an_unchanged_origin_does_not_excuse_an_altered_peer_receipt() {
    let peer = origins::other_run();
    let key = peer
        .iter()
        .find(|row| row.table == "report_receipts")
        .unwrap()
        .key
        .clone();
    let e = example(peer, |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    assert!(matches(&e, &h, &mut db));
    evidence::replace(&db, "report_receipts", &key, |receipt| {
        let version = receipt["expectedTaskVersion"].as_u64().unwrap();
        receipt["expectedTaskVersion"] = json!(version + 1);
    });
    assert!(!matches(&e, &h, &mut db));
}

#[test]
fn a_fully_linked_row_can_still_have_the_wrong_balance_or_body() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    for table in [
        "report_receipts",
        "report_heads",
        "objects",
        "research_control_inputs",
        "quota_usage",
    ] {
        let c = db.transaction().unwrap();
        let sql = format!("SELECT key,value FROM main.{table} WHERE sequence=?1");
        let (key, bytes) = c
            .query_row(&sql, [i64::try_from(PUBLISH).unwrap()], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .unwrap();
        let mut row: Value = serde_json::from_slice(&bytes).unwrap();
        match table {
            "quota_usage" => row["used"] = json!("1"),
            "report_receipts" => row["expectedTaskVersion"] = json!(0),
            "report_heads" => row["head"]["reportVersion"] = json!(2),
            "objects" => row["body"]["reportVersion"] = json!(2),
            _ => row["body"]["inputRevision"] = json!(1),
        }
        let new = canonical(&row).unwrap();
        assert_ne!(new, bytes);
        assert_eq!(
            c.execute(
                &format!("UPDATE main.{table} SET value=?1 WHERE key=?2"),
                [new, key]
            )
            .unwrap(),
            1
        );
        assert!(check(&e, &h, &c, &mut Budget::new()).is_none(), "{table}");
    }
    assert!(matches(&e, &h, &mut db));
}

#[test]
fn a_coherent_old_link_cannot_stand_in_for_a_replacement_at_c() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let h = prior.transaction().unwrap();
    let mut db = published(&e);
    // Try the old run unchanged, then the new body with all three link
    // representations agreeing on the predecessor.
    for row in [
        &e.local.rows["run"],
        &e.local.rows["after"]["research_run_controls"],
    ] {
        let c = db.transaction().unwrap();
        let link = &e.before.predecessor;
        let mut value = row["value"].clone();
        value["lastCommit"] = link.clone();
        assert_eq!(
            c.execute(
                "UPDATE research_run_controls SET value=?1, last_commit=?2, sequence=?3",
                (
                    canonical(&value).unwrap(),
                    canonical(link).unwrap(),
                    i64::try_from(H).unwrap()
                ),
            )
            .unwrap(),
            1
        );
        assert!(check(&e, &h, &c, &mut Budget::new()).is_none());
    }
}

#[test]
fn both_snapshots_are_required_and_neither_can_substitute_for_the_other() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut db = published(&e);
    let h = prior.transaction().unwrap();
    let c = db.transaction().unwrap();
    assert!(check(&e, &h, &c, &mut Budget::new()).is_some());
    assert!(check(&e, &c, &h, &mut Budget::new()).is_none());
    assert!(check(&e, &h, &h, &mut Budget::new()).is_none());
    c.execute_batch("ROLLBACK").unwrap();
    assert!(check(&e, &h, &c, &mut Budget::new()).is_none());
}

#[test]
fn a_newer_assessment_does_not_move_the_original_receipt() {
    let mut e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut db = published(&e);
    let original = e.read(&mut Budget::new()).unwrap();
    let later = reassess(&mut e.local);
    e.local.proofs.insert(LATER, later);
    let now = e.local.history.current.clone();
    assert_eq!(now["inputRevision"], 4);
    for _ in 0..2 {
        let h = prior.transaction().unwrap();
        let c = db.transaction().unwrap();
        let verified = check(&e, &h, &c, &mut Budget::new()).unwrap();
        assert_eq!(verified.request, original.request);
        assert_eq!(verified.response, original.response);
        assert_eq!(e.local.history.current, now);
        let latest: Vec<u8> = c
            .query_row("SELECT latest FROM main.store_header", [], |r| r.get(0))
            .unwrap();
        assert_eq!(latest, canonical(&e.after.predecessor).unwrap());
    }
    db.execute(
        "UPDATE main.store_header SET latest=?1",
        [canonical(&e.local.view.predecessor).unwrap()],
    )
    .unwrap();
    let h = prior.transaction().unwrap();
    assert!(!matches(&e, &h, &mut db));
}

#[test]
fn the_independently_populated_pair_preserves_the_original_answer() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut db = published(&e);
    let h = prior.transaction().unwrap();
    let c = db.transaction().unwrap();
    let b = check(&e, &h, &c, &mut Budget::new()).unwrap();
    let r = &e.local.rows["registry"];
    assert_eq!(b.request, canonical(&r["request"]).unwrap());
    assert_eq!(
        b.response,
        canonical(&r["receiptRow"]["value"]["response"]).unwrap()
    );
    assert_eq!(e.after.control.run - e.before.control.run, 4211);
}

#[test]
fn the_second_snapshot_cannot_reset_the_discovery_budget() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut db = published(&e);
    let h = prior.transaction().unwrap();
    let c = db.transaction().unwrap();
    // Independent SQLite counts. Header and catalog, thirty empty
    // families, proof shape, two proof pages and their end probes,
    // twelve original proofs, thirteen at C and the checked manifest.
    let fixed = 11 + 67 + 30 * 8 + 6 + (2 + 12) + (2 + 13) + 1;
    // Each view has 32 active shapes and EOF probes. The 62 rows in
    // 24 occupied tables at H become 66 in 27 tables at C.
    let scans = 2 * 32 * (7 + 1) + (24 + 62) + (27 + 66);
    let mut exact = Budget::new();
    for _ in 0..4096 - (proposal_observations() + fixed + scans) {
        exact.observe().unwrap();
    }
    // Independent SQL lengths for this fixture. Charge the catalog names,
    // header, direct proofs, decoded manifest and both sets of schema reads.
    let name = "profile_registrations".len();
    let shape = 2 * name + "keyBLOBvalueBLOBlast_commitBLOBsequenceINTEGER".len();
    let effect = canonical(&super::super::insert(&registration::row()))
        .unwrap()
        .len()
        + 1;
    let prefix: i64 = h.query_row(
        "SELECT sum(length(sequence)+length(body)+length(change_digest)) FROM main.commit_proof",
        [], |row| row.get(0),
    ).unwrap();
    let metadata = 1250
        + name
        + 449
        + 53_831
        + effect
        + 4655
        + 2598
        + 5426
        + 2 * shape
        + usize::try_from(prefix).unwrap();
    // Key, value, link and sequence columns at H and C. Recomputing the
    // changes also takes the original and final keys and unlinked bodies.
    let stored: i64 = h
        .query_row(
            "SELECT length(key)+length(value)+length(last_commit)+length(sequence)
         FROM main.profile_registrations",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let registration = usize::try_from(stored).unwrap();
    // Six untouched workspace counters still carry their initializer link.
    let report = json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},
        "resource":"report-retained-bytes"});
    let (count, size): (i64, i64) = h
        .query_row(
            "SELECT count(*), sum(length(key)+length(value)+length(last_commit)+length(sequence))
         FROM main.quota_usage WHERE sequence=1 AND key<>?1",
            [canonical(&report).unwrap()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(count, 6);
    let extra = usize::try_from(size).unwrap();
    let bytes = metadata + 94_952 + 103_517 + 2 * (registration + extra) + 4660 + 11_659;
    let mut proposal = Budget::new();
    e.read_at(&h, &mut proposal).unwrap();
    exact.charge(proposal.remaining_bytes() - bytes).unwrap();

    let mut short = exact;
    short.observe().unwrap();
    assert!(check(&e, &h, &c, &mut short).is_none());
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(check(&e, &h, &c, &mut short).is_none());
    assert!(check(&e, &h, &c, &mut exact).is_some());
    assert!(exact.observe().is_none());
    assert_eq!(exact.remaining_bytes(), 0);
}
