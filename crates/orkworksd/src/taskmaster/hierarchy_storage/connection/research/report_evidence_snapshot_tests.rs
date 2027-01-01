//! Keep each logical projection and its direct proofs fixed while changing SQLite.
use super::super::super::super::insert as insertion_of;
use super::*;

fn two_revisions() -> Example {
    custody::citations::cited(|_| {})
}

#[test]
fn a_result_digest_cannot_supply_a_missing_original_candidate() {
    let (rows, changes) = peer_rows(|_| {});
    let e = with_proofs(rows, |seq, m| {
        if seq == H {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .extend_from_slice(&changes);
        }
    });
    assert!(e.local.verify().is_some());
    assert!(!accepted(&e, &mut snapshot(&e)));
}

#[test]
fn a_complete_evaluation_history_requires_its_current_head() {
    let e = two_revisions();
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let head = e.retained.rows[0]
        .entries
        .iter()
        .find(|r| r.table == "heads" && r.key["kind"] == "assignment-evaluation")
        .unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM heads WHERE key=?1",
            [canonical(&head.key).unwrap()]
        )
        .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_last_evaluation_owns_the_head_link_through_a_later_assessment() {
    let mut e = two_revisions();
    let key = e.retained.rows[0]
        .entries
        .iter()
        .find(|r| r.table == "heads" && r.key["kind"] == "assignment-evaluation")
        .unwrap()
        .key
        .clone();
    let older = e.proof_link(PRIOR);
    let mut before = snapshot(&e);
    let h = before.transaction().unwrap();
    let mut db = stored::published(&e);
    let receipt = {
        let c = db.transaction().unwrap();
        stored::check(&e, &h, &c, &mut Budget::new())
            .unwrap()
            .response
    };
    retained::assess(&mut e, &db, |_| {});
    {
        let later = db.transaction().unwrap();
        assert_eq!(
            retained::read(&e, &h, &later, &mut Budget::new())
                .unwrap()
                .response,
            receipt
        );
    }
    // The digest excludes lastCommit. Replace all three physical copies.
    replace(&db, "heads", &key, |v| v["lastCommit"] = older.clone());
    let later = db.transaction().unwrap();
    assert!(retained::read(&e, &h, &later, &mut Budget::new()).is_none());
    let mut changed = snapshot(&e);
    replace(&changed, "heads", &key, |v| v["lastCommit"] = older);
    assert!(!accepted(&e, &mut changed));
}

#[test]
fn an_unobserved_shared_record_cannot_appear_only_in_a_direct_proof() {
    let e = peer_result();
    let mut writes: Vec<_> = e.retained.rows[0]
        .entries
        .iter()
        .filter(|r| {
            matches!(
                r.key["kind"].as_str(),
                Some("assignment-result" | "assignment-result-candidate")
            )
        })
        .map(effect)
        .collect();
    assert_eq!(writes.len(), 3);
    let reference = &writes.iter().find(|r| r["table"] == "heads").unwrap()["key"];
    let link = json!({"key":reference,"digest":"3".repeat(64)});
    writes.push(insertion_of(&json!({"table":"dependencies","key":{
        "consumer":link,"target":link,"purpose":"review-input"},"value":{}})));
    for write in writes {
        let e = after_start(|m| m["changes"].as_array_mut().unwrap().push(write.clone()));
        assert!(e.local.verify().is_some());
        assert!(!accepted(&e, &mut snapshot(&e)), "{}", write["table"]);
    }
}

#[test]
fn a_non_report_key_cannot_cover_substituted_object_bytes() {
    let e = peer_result();
    assert!(accepted(&e, &mut snapshot(&e)));
    for row in e.retained.rows[0].entries.iter().filter(|r| {
        matches!(
            r.key["kind"].as_str(),
            Some("assignment-result" | "assignment-result-candidate")
        )
    }) {
        let mut db = snapshot(&e);
        replace(&db, row.table, &row.key, |v| {
            if row.table == "heads" {
                v["target"]["digest"] = json!("d".repeat(64));
            } else if row.key["kind"] == "assignment-result-candidate" {
                v["body"]["authorityGeneration"]["generation"] = json!("d".repeat(64));
            } else {
                v["body"]["candidateDigest"] = json!("d".repeat(64));
            }
        });
        assert!(!accepted(&e, &mut db), "{}", row.table);
    }
}

#[test]
fn preparation_and_the_result_proof_must_agree_on_existence_owner_and_bytes() {
    use crate::taskmaster::hierarchy_storage::connection::research::{
        recount::Source, recount_tests,
    };
    let candidate = "assignment-result-candidate";
    let result = "assignment-result";
    for (case, kind) in [
        ("later", candidate),
        ("later", result),
        ("gone", result),
        ("valid", result),
        ("valid", candidate),
        ("omitted", candidate),
        ("omitted", result),
        ("owner", candidate),
        ("owner", result),
        ("bytes", candidate),
        ("bytes", result),
        ("before-attachment", candidate),
        ("before-attachment", result),
    ] {
        let only_candidate =
            kind == candidate && matches!(case, "valid" | "later" | "before-attachment");
        let (mut rows, changes) = if case == "before-attachment" {
            let (prefix, _) = vectors();
            with_prior_result(&prefix["chain"]["assignment"]["assignmentIdentity"], |_| {})
        } else {
            peer_rows(|_| {})
        };
        let first = add_candidate(&mut rows);
        let mut prepared = rows
            .iter()
            .filter(|row| row.table == "objects" && row.key["kind"] != "research-report")
            .map(|row| (row.key.clone(), row.committed.clone()))
            .collect::<Vec<_>>();
        let runs = initial_runs(&rows);
        let mut e = match case {
            "later" => peer_result(),
            "gone" => example(origins::other_run(), |_| {}),
            _ => {
                let at = if only_candidate { H } else { EARLY + 1 };
                custody::with_writes(
                    rows,
                    runs,
                    BTreeMap::from([(EARLY, vec![first]), (at, changes)]),
                )
            }
        };
        let mut db = snapshot(&e);
        // Only the proposal can be visible if the result came later.
        if only_candidate {
            prepared.retain(|(key, _)| key["kind"] == candidate);
        }
        let inventory = e.local.p.inventory.as_mut().unwrap();
        for (key, mut value) in prepared {
            let target = key["kind"] == kind;
            if target && case == "omitted" {
                continue;
            }
            if target && case == "bytes" {
                value["body"]["authorityGeneration"]["generation"] = json!("c".repeat(64));
            }
            recount_tests::add(
                inventory,
                key,
                Source::Object {
                    body: value["body"].take(),
                    digest: value["digest"].take(),
                },
            );
            if target && case == "owner" {
                inventory.ranges.get_mut("objects").unwrap().owners[0]
                    .entries
                    .last_mut()
                    .unwrap()
                    .owner["runId"] = json!("other");
            }
        }
        assert_eq!(accepted(&e, &mut db), case == "valid", "{case} {kind}");
    }
}

pub(super) fn replace(db: &Connection, table: &str, key: &Value, alter: impl FnOnce(&mut Value)) {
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

pub(super) fn before_h(rows: Vec<Row>, before: &[Value], at_h: &[Value]) -> (Example, Value) {
    let prev = prior_predecessor();
    let manifest = json!({"schemaVersion":7, "workspaceId":"workspace-1",
        "storageEpoch":prev["storageEpoch"], "commitSequence":PRIOR.to_string(), "predecessor":prev,
        "commandKind":"test-only", "claim":null, "changes":before});
    let link = json!({"storageEpoch":prev["storageEpoch"], "commitSequence":PRIOR.to_string(),
        "changeDigest":domain(CHANGE_DOMAIN, &manifest).unwrap()});
    let mut e = with_proofs(rows, |seq, m| {
        if seq == H {
            m["predecessor"] = link.clone();
            m["changes"].as_array_mut().unwrap().extend_from_slice(at_h);
        }
    });
    e.local.proofs.insert(PRIOR, canonical(&manifest).unwrap());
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
fn even_an_uncited_output_source_needs_its_backing_payload() {
    let row = output_source();
    let key = row.key.clone();
    let change = effect(&row);
    let (e, link) = before_h(vec![row], &[change], &[]);
    let mut db = snapshot(&e);
    replace(&db, "objects", &key, |v| v["lastCommit"] = link);
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_independent_result_requires_its_own_direct_proof_in_both_places() {
    for seq in [SUBJECT_CANDIDATE, SUBJECT_RESULT] {
        let mut e = two_revisions();
        let manifest: Value = serde_json::from_slice(&e.roots[&seq]).unwrap();
        assert_eq!(manifest["predecessor"], e.proof_link(seq - 1));
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        let proof = e.roots.remove(&seq).unwrap();
        assert!(!accepted(&e, &mut db));
        e.roots.insert(seq, proof);
        assert!(accepted(&e, &mut db));
        assert_eq!(
            db.execute("DELETE FROM commit_proof WHERE sequence=?1", [seq as i64])
                .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db));
    }
}

#[test]
fn a_known_write_cannot_disappear_from_both_storage_and_the_inventory() {
    let change = effect(&output_source());
    let e = after_start(|m| {
        m["changes"].as_array_mut().unwrap().push(change.clone());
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
            .filter(|r| matches!(r.table, "objects" | "report_heads" | "report_receipts"))
            .collect();
        let mut early = vec![effect(&rows[0])];
        let mut late = vec![];
        let link_change = insertion_of(&json!({"table":"dependencies", "key":edge, "value":{}}));
        if split {
            late.push(link_change);
        } else {
            early.insert(0, link_change);
        }
        // All individual commitments are correct. The source precedes H,
        // its dependency may follow, and the target report only appears at H.
        let (mut e, link) = before_h(rows, &early, &late);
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
            .filter(|r| r.key == *key)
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
        let (mut e, previous) = origins::report_before_h(rows, effects, &at_h);
        e.local.proofs.insert(PRIOR, canonical(&previous).unwrap());
        let view = &e.retained.rows[0].view;
        e.custody.forward = capture(view, vec![edge.clone()]);
        e.custody.reverse = capture(view, vec![edge.clone()]);
        let mut db = snapshot(&e);
        if delayed {
            let link = json!({"storageEpoch":previous["storageEpoch"],"commitSequence":PRIOR.to_string(),
                "changeDigest":domain(CHANGE_DOMAIN, &previous).unwrap()});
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
        // Even a recognized purpose needs real endpoints and an insertion proof.
        assert!(!accepted(&e, &mut db), "{change}");
    }
}
