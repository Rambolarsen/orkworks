//! Exercise a current SQL snapshot that has advanced past the first report.
//! The original report remains at C. No connection preserves the store at C.
use super::super::super::super::insert as insertion_of;
use super::*;
use rusqlite::Transaction;

const RUN: &str = "research_run_controls";
const INPUT: &str = "research_control_inputs";

fn row(db: &Connection, table: &str, key: &Value) -> Value {
    let bytes: Vec<u8> = db
        .query_row(
            &format!("SELECT value FROM main.{table} WHERE key=?1"),
            [canonical(key).unwrap()],
            |r| r.get(0),
        )
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    json!({"table":table,"key":key,"value":value})
}

fn bytes(row: &Value) -> usize {
    let mut body = row["value"].clone();
    body.as_object_mut().unwrap().remove("lastCommit").unwrap();
    canonical(&row["key"]).unwrap().len() + canonical(&body).unwrap().len()
}

// Populate the later state from the preceding physical rows and the
// parent's next input. No production accounting or write helper participates.
fn assess(e: &mut Example, db: &Connection, alter: impl FnOnce(&mut [Value])) {
    install(e, db, alter, |_| {});
}

fn install(
    e: &mut Example,
    db: &Connection,
    alter: impl FnOnce(&mut [Value]),
    change_proof: impl FnOnce(&mut Value),
) {
    let key = e.local.rows["after"][RUN]["key"].clone();
    let mut replacements = vec![row(db, RUN, &key)];
    let proof = reassess_input(&mut e.local, |input, manifest| {
        let changes = manifest["changes"].as_array_mut().unwrap();
        let before = bytes(&replacements[0]);
        let run = &mut replacements[0]["value"]["body"];
        run["runVersion"] = json!(run["runVersion"].as_u64().unwrap() + 1);
        let mut pointer = input["key"].clone();
        pointer["inputDigest"] = input["value"]["body"]["inputDigest"].clone();
        run["currentInput"] = pointer;
        let delta = bytes(input) + bytes(&replacements[0]) - before;
        for (key, _) in &e.origins {
            if key["resource"] == "child-control-retained-bytes" {
                let mut ledger = row(db, "quota_usage", key);
                let used: usize = ledger["value"]["used"].as_str().unwrap().parse().unwrap();
                ledger["value"]["used"] = json!((used + delta).to_string());
                replacements.push(ledger);
            }
        }
        assert_eq!(replacements.len(), 3);
        alter(&mut replacements);
        for next in &replacements {
            let prior = row(db, next["table"].as_str().unwrap(), &next["key"]);
            let mut change = insertion_of(next);
            change["beforeDigest"] = insertion_of(&prior)["afterDigest"].take();
            changes.push(change);
        }
        changes.sort_by_cached_key(|v| (v["table"].to_string(), canonical(&v["key"]).unwrap()));
        change_proof(manifest);
    });
    let d = &e.local.view.predecessor;
    let seq: i64 = d["commitSequence"].as_str().unwrap().parse().unwrap();
    for mut next in replacements {
        next["value"]["lastCommit"] = d.clone();
        evidence::replace(db, next["table"].as_str().unwrap(), &next["key"], |v| {
            *v = next["value"].clone()
        });
    }
    let input = e.local.history.inputs[0].entries.last().unwrap();
    insert(
        db,
        INPUT,
        &canonical(&input["key"]).unwrap(),
        &canonical(&input["value"]).unwrap(),
        d,
    );
    db.execute(
        "INSERT INTO main.commit_proof VALUES (?1,?2,?3)",
        (seq, &proof, d["changeDigest"].as_str().unwrap()),
    )
    .unwrap();
    assert_eq!(
        db.execute(
            "UPDATE main.store_header SET latest=?1",
            [canonical(d).unwrap()]
        )
        .unwrap(),
        1
    );
    assert!(e.local.proofs.insert(seq as u64, proof).is_none());
}

fn read(
    e: &Example,
    before: &Transaction<'_>,
    current: &Transaction<'_>,
    budget: &mut Budget,
) -> Option<Binding> {
    let submitted = canonical(&e.local.rows["registry"]["request"]).unwrap();
    e.with_publication(|p, local| p.verify_retained(before, current, local, &submitted, budget))
}

#[test]
fn two_reads_return_the_original_report_while_the_later_assessment_stays_current() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    let h = before.transaction().unwrap();
    let prior = e.read_at(&h, &mut Budget::new()).unwrap();
    for revision in 4..=5 {
        assess(&mut e, &db, |_| {});
        // A valid original projection includes these later input proofs.
        assert!(e.read_at(&h, &mut Budget::new()).is_some());
        assert_eq!(e.local.history.current["inputRevision"], revision);
        let changes = db.total_changes();
        let accepted = e.after.control.run;
        let key = e
            .origins
            .iter()
            .map(|(k, _)| k)
            .find(|k| {
                k["resource"] == "child-control-retained-bytes" && k["owner"]["kind"] == "run"
            })
            .unwrap();
        for _ in 0..2 {
            let current = db.transaction().unwrap();
            let verified = read(&e, &h, &current, &mut Budget::new()).unwrap();
            assert_eq!(verified.request, prior.request);
            assert_eq!(verified.response, prior.response);
            let latest: Vec<u8> = current
                .query_row("SELECT latest FROM main.store_header", [], |r| r.get(0))
                .unwrap();
            assert_eq!(latest, canonical(&e.local.view.predecessor).unwrap());
            let run = row(&current, RUN, &e.local.rows["after"][RUN]["key"]);
            assert_eq!(
                run["value"]["body"]["currentInput"],
                e.local.history.current
            );
            assert_eq!(run["value"]["body"]["runVersion"], 11 + revision - 3);
            assert_eq!(
                row(&current, "quota_usage", key)["value"]["used"],
                (accepted + 3500 * (revision - 3)).to_string()
            );
            assert_eq!(current.total_changes(), changes);
        }
    }
}

#[test]
fn a_valid_history_does_not_excuse_a_missing_original_row_or_proof_today() {
    let mut e = example(origins::other_run(), |_| {});
    let mut before = snapshot(&e);
    let h = before.transaction().unwrap();
    let mut db = stored::published(&e);
    assess(&mut e, &db, |_| {});
    assert!(read(&e, &h, &db.transaction().unwrap(), &mut Budget::new()).is_some());
    let input = &e.local.history.inputs[0].entries;
    for (table, key) in [
        ("objects", &e.object["key"]),
        ("report_heads", &e.local.rows["registry"]["headRow"]["key"]),
        (
            "report_receipts",
            &e.local.rows["registry"]["receiptRow"]["key"],
        ),
        (INPUT, &input[0]["key"]),
        (INPUT, &input[1]["key"]),
        (INPUT, &input[2]["key"]),
    ] {
        let edit = db.transaction().unwrap();
        assert_eq!(
            edit.execute(
                &format!("DELETE FROM main.{table} WHERE key=?1"),
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(
            read(&e, &h, &edit, &mut Budget::new()).is_none(),
            "missing {table}"
        );
    }
    for seq in [PLAN, ATTACH, H, PUBLISH, LATER] {
        let edit = db.transaction().unwrap();
        assert_eq!(
            edit.execute(
                "DELETE FROM main.commit_proof WHERE sequence=?1",
                [seq as i64]
            )
            .unwrap(),
            1
        );
        assert!(
            read(&e, &h, &edit, &mut Budget::new()).is_none(),
            "missing proof at {seq}"
        );
    }
    assert!(read(&e, &h, &db.transaction().unwrap(), &mut Budget::new()).is_some());
}

#[test]
fn compare_the_complete_submitted_request_at_publication_and_later() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    let h = before.transaction().unwrap();
    let (_, components) = vectors();
    let registry = &components["registryComponents"];
    let request = &registry["request"];
    let submitted = canonical(request).unwrap();
    let response = canonical(&registry["receiptRow"]["value"]["response"]).unwrap();
    let mut task = request.clone();
    task["expectedTaskVersion"] = json!(request["expectedTaskVersion"].as_u64().unwrap() + 1);
    let mut other = request.clone();
    let report = &mut other["report"];
    report["limitations"] = json!(["A different limitation."]);
    report.as_object_mut().unwrap().remove("contentDigest");
    report["contentDigest"] = json!(domain("orkworks.research-report.v1", report).unwrap());
    let mismatches = [
        canonical(&task).unwrap(),
        canonical(&other).unwrap(),
        [submitted.as_slice(), b" "].concat(),
        vec![],
        vec![b'x'; 32769],
    ];
    for later in [false, true] {
        if later {
            assess(&mut e, &db, |_| {});
        }
        let current = db.transaction().unwrap();
        let submit = |bytes: &[u8]| {
            e.with_publication(|p, local| {
                p.verify_retained(&h, &current, local, bytes, &mut Budget::new())
            })
        };
        assert_eq!(submit(&submitted).unwrap().response, response);
        for bytes in &mismatches {
            assert!(submit(bytes).is_none());
        }
    }
}

#[test]
fn the_two_readers_require_their_respective_headers_and_live_transactions() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut published = stored::published(&e);
    let mut db = stored::published(&e);
    assess(&mut e, &db, |_| {});
    let h = before.transaction().unwrap();
    let c = published.transaction().unwrap();
    let d = db.transaction().unwrap();
    let original =
        |at| e.with_publication(|p, local| p.verify_stored(&h, at, local, &mut Budget::new()));
    assert!(original(&c).is_some());
    assert!(original(&d).is_none());
    assert!(read(&e, &h, &c, &mut Budget::new()).is_none());
    assert!(read(&e, &c, &d, &mut Budget::new()).is_none());
    assert!(read(&e, &h, &d, &mut Budget::new()).is_some());
    d.execute_batch("ROLLBACK").unwrap();
    assert!(d.is_autocommit());
    assert!(read(&e, &h, &d, &mut Budget::new()).is_none());
}

#[test]
fn each_row_needs_its_own_origin_even_when_its_body_matches() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    assess(&mut e, &db, |_| {});
    let h = before.transaction().unwrap();
    let c = &e.after.predecessor;
    let d = &e.local.view.predecessor;
    let inputs = &e.local.history.inputs[0].entries;
    let ledger = &e
        .origins
        .iter()
        .find(|(k, _)| k["resource"] == "child-control-retained-bytes")
        .unwrap()
        .0;
    for (table, key, wrong) in [
        (
            "report_receipts",
            &e.local.rows["registry"]["receiptRow"]["key"],
            d,
        ),
        ("objects", &e.object["key"], d),
        (INPUT, &inputs[1]["key"], d),
        (INPUT, &inputs[2]["key"], c),
        (RUN, &e.local.rows["after"][RUN]["key"], c),
        ("quota_usage", ledger, c),
    ] {
        let edit = db.transaction().unwrap();
        evidence::replace(&edit, table, key, |v| v["lastCommit"] = wrong.clone());
        assert!(read(&e, &h, &edit, &mut Budget::new()).is_none(), "{table}");
    }
    assert!(read(&e, &h, &db.transaction().unwrap(), &mut Budget::new()).is_some());
}

fn adjust(rows: &mut [Value], delta: i64) {
    for ledger in &mut rows[1..] {
        let used = ledger["value"]["used"]
            .as_str()
            .unwrap()
            .parse::<i64>()
            .unwrap();
        ledger["value"]["used"] = json!((used + delta).to_string());
    }
}

#[test]
fn matching_rows_and_proofs_cannot_authorize_the_wrong_run_or_charge() {
    for case in 0..4 {
        let mut e = example(vec![], |_| {});
        let mut before = snapshot(&e);
        let mut db = stored::published(&e);
        let stale = e.local.history.current.clone();
        assess(&mut e, &db, |rows| match case {
            0 => adjust(rows, -1),
            1 => adjust(rows, 1),
            2 => rows[0]["value"]["body"]["runVersion"] = json!(13),
            _ => rows[0]["value"]["body"]["currentInput"] = stale,
        });
        let h = before.transaction().unwrap();
        assert!(e.read_at(&h, &mut Budget::new()).is_some(), "case {case}");
        let current = db.transaction().unwrap();
        assert!(
            read(&e, &h, &current, &mut Budget::new()).is_none(),
            "case {case}"
        );
    }
}

#[test]
fn correct_final_balances_cannot_cover_an_intermediate_overcharge() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    assess(&mut e, &db, |rows| adjust(rows, 1));
    assess(&mut e, &db, |rows| adjust(rows, -1));
    let h = before.transaction().unwrap();
    assert!(e.read_at(&h, &mut Budget::new()).is_some());
    for (key, old) in &e.origins {
        if key["resource"] == "child-control-retained-bytes" {
            let used = old["used"].as_str().unwrap().parse::<usize>().unwrap();
            assert_eq!(
                row(&db, "quota_usage", key)["value"]["used"],
                (used + 4211 + 7000).to_string()
            );
        }
    }
    assert!(read(&e, &h, &db.transaction().unwrap(), &mut Budget::new()).is_none());
}

#[test]
fn both_control_balances_include_input_and_pointer_growth_at_revision_ten() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    for _ in 4..=10 {
        assess(&mut e, &db, |_| {});
    }
    let h = before.transaction().unwrap();
    let d = db.transaction().unwrap();
    assert!(read(&e, &h, &d, &mut Budget::new()).is_some());
    assert_eq!(e.local.history.current["inputRevision"], 10);
    // Two revisions appear in the input key and body, one in the
    // decision. The mutable run pointer holds the same two revisions.
    let delta = 4211 + 6 * 3500 + 3505 + 2;
    for (key, old) in &e.origins {
        if key["resource"] == "child-control-retained-bytes" {
            let used = old["used"].as_str().unwrap().parse::<usize>().unwrap();
            assert_eq!(
                row(&d, "quota_usage", key)["value"]["used"],
                (used + delta).to_string()
            );
        }
    }
}

#[test]
fn a_reservation_label_cannot_substitute_for_the_original_publication() {
    let mut e = example(vec![], |m| m["commandKind"] = json!("child-source-reserve"));
    let mut before = snapshot(&e);
    let mut db = stored::published(&e);
    assess(&mut e, &db, |_| {});
    let h = before.transaction().unwrap();
    let d = db.transaction().unwrap();
    assert!(read(&e, &h, &d, &mut Budget::new()).is_none());
}

#[test]
fn every_reassessment_requires_one_complete_uninterrupted_proof() {
    for case in [
        "gap",
        "missing run",
        "extra write",
        "wrong predecessor",
        "research-source-attach",
        "child-source-reserve",
        "report-publication",
        "hierarchy-storage-journal",
    ] {
        let mut e = example(vec![], |_| {});
        let mut before = snapshot(&e);
        let mut db = stored::published(&e);
        let mut extra = row(
            &db,
            "quota_usage",
            &e.origins
                .iter()
                .find(|(k, _)| k["resource"] == "report-retained-bytes")
                .unwrap()
                .0,
        );
        let mut changed = insertion_of(&extra);
        changed["beforeDigest"] = changed["afterDigest"].take();
        extra["value"]["used"] = json!("1");
        changed["afterDigest"] = insertion_of(&extra)["afterDigest"].take();
        install(
            &mut e,
            &db,
            |_| {},
            |m| match case {
                "gap" => {
                    m["predecessor"]["commitSequence"] = json!(LATER.to_string());
                    m["commitSequence"] = json!((LATER + 1).to_string());
                }
                "missing run" => m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|c| c["table"] != RUN),
                "extra write" => {
                    let changes = m["changes"].as_array_mut().unwrap();
                    changes.push(changed);
                    changes.sort_by_cached_key(|v| {
                        (v["table"].to_string(), canonical(&v["key"]).unwrap())
                    });
                }
                "wrong predecessor" => {
                    let run = m["changes"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|c| c["table"] == RUN)
                        .unwrap();
                    run["beforeDigest"] = json!("a".repeat(64));
                }
                kind => m["commandKind"] = json!(kind),
            },
        );
        let h = before.transaction().unwrap();
        // The original result and all the required immutable inputs still match.
        assert!(
            e.read_at(&h, &mut Budget::new()).is_some(),
            "original {case}"
        );
        assert!(
            read(&e, &h, &db.transaction().unwrap(), &mut Budget::new()).is_none(),
            "{case}"
        );
    }
}

#[test]
fn retained_reads_share_the_original_observation_and_byte_limits() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut published = stored::published(&e);
    let mut db = stored::published(&e);
    assess(&mut e, &db, |_| {});
    let h = before.transaction().unwrap();
    let c = published.transaction().unwrap();
    let d = db.transaction().unwrap();
    // Hold the logical history fixed. The original-pair test independently
    // accounts for the H and C comparisons. Measure only the extra work.
    let mut baseline = Budget::new();
    e.with_publication(|p, local| p.verify_stored(&h, &c, local, &mut baseline))
        .unwrap();
    let input: i64 = d
        .query_row(
            "SELECT length(key)+length(value)+length(last_commit)+length(sequence)
             FROM main.research_control_inputs WHERE sequence=?1",
            [LATER as i64],
            |r| r.get(0),
        )
        .unwrap();
    // The other three rows change without growing in this fixture.
    // Read D's proof directly and decode it once to check all four changes.
    let proof = 2 * e.local.proofs[&LATER].len() + LATER.to_string().len() + 64;
    let replay = 3500 + 2 * 2061;
    let extra = 1363 + proof + replay + usize::try_from(input).unwrap() + 3500;
    let mut exact = Budget::new();
    exact.charge(baseline.remaining_bytes() - extra).unwrap();
    // Request, SQL proof, proof replay, additional input in the same page.
    for _ in 0..4 {
        baseline.observe().unwrap();
    }
    while baseline.observe().is_some() {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(read(&e, &h, &d, &mut short).is_none());
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(read(&e, &h, &d, &mut short).is_none());
    assert!(read(&e, &h, &d, &mut exact).is_some());
    assert_eq!(exact.remaining_bytes(), 0);
    assert!(exact.observe().is_none());
}
