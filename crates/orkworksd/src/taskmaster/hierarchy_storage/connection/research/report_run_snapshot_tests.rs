//! Keep the original report, owner index and proofs fixed while changing SQLite.
use super::super::super::super::insert as insertion_of;
use super::*;

fn runs(e: &Example) -> impl Iterator<Item = &Row> {
    e.retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .filter(|r| r.table == "run_states")
}

#[test]
fn each_original_owner_must_be_present_in_the_store() {
    let e = custody::citations::cited(|_| {});
    assert_eq!(runs(&e).count(), 3);
    for row in runs(&e) {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        assert_eq!(
            db.execute(
                "DELETE FROM run_states WHERE key = ?1",
                [canonical(&row.key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db));
    }
}

#[test]
fn the_stored_initial_state_must_match_the_retained_record() {
    let e = custody::historical(|_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let key = &runs(&e).next().unwrap().key;
    evidence::replace(&db, "run_states", key, |v| {
        v["state"]["parentSessionId"] = json!("other-parent");
    });
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_matching_parent_cannot_substitute_an_unrelated_commit() {
    let e = custody::historical(|_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let key = &runs(&e).next().unwrap().key;
    evidence::replace(&db, "run_states", key, |v| {
        v["lastCommit"] = e.local.p.reservation_commit.clone();
    });
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_missing_table_cannot_mean_no_historical_runs() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute("DROP TABLE run_states", []).unwrap();
    assert!(!accepted(&e, &mut db));
}

#[test]
fn matching_omissions_cannot_hide_the_publishing_run() {
    let e = with_runs(vec![], vec![], |_, _| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn the_original_producer_definition_and_goal_are_independent_of_the_seed() {
    for field in [
        "goalDigest",
        "runDefinitionDigest",
        "bootstrapConfigurationDigest",
    ] {
        let (prefix, _) = vectors();
        let mut root = prefix["chain"]["startup"]["context"]["run"].clone();
        root[field] = json!("0".repeat(64));
        // Recalculate the input digest, both owner indexes, the insertion
        // and its links. Only the independently selected root contradicts it.
        let e = with_runs(
            vec![],
            vec![(ADMIT, custody::owners::seed(&root))],
            |_, _| {},
        );
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{field}");
    }
}

#[test]
fn an_original_link_needs_the_exact_insertion() {
    for case in 0..3 {
        let e = with_proofs(vec![], |seq, m| {
            if seq == ADMIT {
                let changes = m["changes"].as_array_mut().unwrap();
                let i = changes
                    .iter()
                    .position(|c| c["table"] == "run_states")
                    .unwrap();
                match case {
                    0 => {
                        changes.remove(i);
                    }
                    1 => changes[i]["beforeDigest"] = json!("7".repeat(64)),
                    _ => changes[i]["afterDigest"] = json!("7".repeat(64)),
                }
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "case {case}");
    }
}

#[test]
fn a_report_cannot_create_its_own_run() {
    let rows = origins::other_run();
    let mut runs = initial_runs(&rows);
    runs[1].0 = H;
    let e = with_runs(rows, runs, |_, _| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn run_creation_must_precede_the_parent_and_create_both_ledgers() {
    // Use a free slot after START. PLAN already replaces both balances.
    for seq in [ADMIT, PEER_ADMIT] {
        let mut runs = initial_runs(&[]);
        runs[0].0 = seq;
        let e = with_runs(vec![], runs, |_, _| {});
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), seq == ADMIT);
    }
}

#[test]
fn the_original_control_and_selector_determine_the_admission_charge() {
    for case in [
        "research_run_controls",
        "research_lifecycle_state",
        "quota_usage",
        "claim",
    ] {
        let e = with_proofs(vec![], |seq, m| {
            if seq != ADMIT {
                return;
            }
            if case == "claim" {
                m["claim"] = json!({"different":true});
                return;
            }
            let change = m["changes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| {
                    c["table"] == case
                        && (case != "quota_usage"
                            || c["key"]["resource"] == "child-control-retained-bytes")
                })
                .unwrap();
            change["afterDigest"] = json!("f".repeat(64));
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn a_run_id_requires_a_canonical_epoch_and_positive_sequence() {
    for run in [
        "peer".to_owned(),
        format!("{}-01", "a".repeat(64)),
        format!("{}-9223372036854775808", "a".repeat(64)),
    ] {
        let mut rows = initial_runs(&[]);
        let mut peer = custody::owners::peer();
        peer.key["runId"] = json!(run);
        peer.run = peer.key.clone();
        let body = &mut peer.committed;
        body["initialInput"]["runId"] = json!(run);
        body["state"]["runId"] = json!(run);
        body["state"]["inputDigest"] =
            json!(domain("orkworks.preparation-input.v1", &body["initialInput"]).unwrap());
        rows.push((PEER_ADMIT, peer));
        let e = with_runs(vec![], rows, |_, _| {});
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{run}");
    }
}

#[test]
fn a_run_admitted_after_preparation_needs_its_own_direct_proof() {
    let mut runs = initial_runs(&[]);
    runs.push((PRIOR, custody::owners::peer()));
    let mut e = with_runs(vec![], runs, |_, _| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let proof = e.roots.remove(&PRIOR).unwrap();
    assert!(!accepted(&e, &mut db));
    e.roots.insert(PRIOR, proof);
    assert!(accepted(&e, &mut db));
    assert_eq!(
        db.execute("DELETE FROM commit_proof WHERE sequence=?1", [PRIOR as i64])
            .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_physical_run_range_cannot_hide_an_extra_record_or_a_damaged_column() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    db.execute_batch("CREATE TEMP TABLE run_states AS SELECT * FROM main.run_states WHERE 0")
        .unwrap();
    assert!(accepted(&e, &mut db));
    let row = custody::owners::peer();
    let mut body = row.committed;
    body["lastCommit"] = e.before.predecessor.clone();
    db.execute(
        "INSERT INTO main.run_states VALUES (?1, ?2, ?3, ?4)",
        (
            canonical(&row.key).unwrap(),
            canonical(&body).unwrap(),
            canonical(&e.before.predecessor).unwrap(),
            H as i64,
        ),
    )
    .unwrap();
    assert!(!accepted(&e, &mut db));
    for mutation in [
        "key=CAST(key AS TEXT)",
        "value=CAST(value AS TEXT)",
        "last_commit=CAST(last_commit AS TEXT)",
        "value=CAST(value || x'20' AS BLOB)",
        "sequence=sequence+1",
        "last_commit=x'00'",
    ] {
        let mut db = snapshot(&e);
        assert_eq!(
            db.execute(&format!("UPDATE run_states SET {mutation}"), [])
                .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "{mutation}");
    }
}

#[test]
fn no_replacement_or_unaccounted_insertion_can_disappear_from_the_proofs() {
    for replace in [true, false] {
        let mut row = if replace {
            initial_runs(&[]).pop().unwrap().1
        } else {
            custody::owners::peer()
        };
        let mut change =
            insertion_of(&json!({"table":row.table,"key":row.key,"value":row.committed}));
        if replace {
            change["beforeDigest"] = change["afterDigest"].clone();
            row.committed["state"]["parentSessionId"] = json!("changed");
            change["afterDigest"] = json!(retained_tests::entry(&row).digest);
        }
        let e = with_proofs(vec![], |seq, m| {
            if seq == H {
                m["changes"].as_array_mut().unwrap().push(change.clone());
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

#[test]
fn the_admitted_selector_must_exist_at_preparation_too() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let p = &mut e.local.p;
    let retained = &mut p.inventory.as_mut().unwrap().retained;
    let pos = retained.rows[0]
        .entries
        .iter()
        .position(|r| r.table == "research_lifecycle_state")
        .unwrap();
    let row = retained.rows[0].entries.remove(pos);
    retained.rows[1].offset -= 1;
    let pos = retained.index[0]
        .entries
        .iter()
        .position(|r| r.table == "research_lifecycle_state")
        .unwrap();
    retained.index[0].entries.remove(pos);
    retained.index[1].offset -= 1;
    let pool = &mut p.retained_usage.as_mut().unwrap().control;
    pool.run -= retained_tests::size(&row);
    pool.workspace -= retained_tests::size(&row);
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_proven_admission_cannot_be_relinked_to_an_unproven_selector() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let before_h: Value = serde_json::from_slice(&e.local.proofs[&H]).unwrap();
    let prior = &before_h["predecessor"];
    assert_eq!(prior["commitSequence"], PRIOR.to_string());
    assert!(!e.local.proofs.contains_key(&PRIOR) && !e.roots.contains_key(&PRIOR));
    evidence::replace(&db, "research_lifecycle_state", &e.selector["key"], |v| {
        v["lastCommit"] = prior.clone();
    });
    assert!(!accepted(&e, &mut db));
    e.selector["value"]["lastCommit"] = prior.clone();
    assert!(!accepted(&e, &mut db));
}

fn updated_selector() -> Example {
    // Isolate the physical write projection. An advanced watermark does
    // not qualify a summary, completion decision or its writer.
    let initial = example(vec![], |_| {}).selector;
    let mut current = initial.clone();
    current["value"]["body"]["summaryVersion"] = json!(1);
    let mut change = insertion_of(&current);
    change["beforeDigest"] = insertion_of(&initial)["afterDigest"].clone();
    let (mut e, link) = evidence::before_h(vec![], &[change], &[]);
    current["value"]["lastCommit"] = link;
    e.selector = current;
    let row = e.retained.rows[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "research_lifecycle_state")
        .unwrap();
    let n = retained_tests::size(row);
    row.committed["body"] = e.selector["value"]["body"].clone();
    assert_eq!(retained_tests::size(row), n);
    let updated = retained_tests::entry(row);
    let entry = e.retained.index[0]
        .entries
        .iter_mut()
        .find(|r| r.table == updated.table)
        .unwrap();
    *entry = updated;
    e
}

#[test]
fn a_gap_cannot_allow_the_summary_version_to_go_backwards() {
    let mut e = updated_selector();
    assert!(e.read(&mut Budget::new()).is_some());
    // The proof after preparation is outside this projection. A gap permits an
    // unknown replacement, but the summary counter can never decrease.
    assert!(!e.local.proofs.contains_key(&(PRIOR - 1)));
    let retained = &mut e.local.p.inventory.as_mut().unwrap().retained;
    let prior = retained.rows[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "research_lifecycle_state")
        .unwrap();
    let n = retained_tests::size(prior);
    prior.committed["body"]["summaryVersion"] = json!(2);
    assert_eq!(retained_tests::size(prior), n);
    *retained.index[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "research_lifecycle_state")
        .unwrap() = retained_tests::entry(prior);
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn the_last_selector_write_needs_its_own_proof_and_cannot_borrow_admission() {
    let initial = example(vec![], |_| {}).selector;
    let mut e = updated_selector();
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let proof = e.local.proofs.remove(&PRIOR).unwrap();
    assert!(!accepted(&e, &mut db));
    e.local.proofs.insert(PRIOR, proof);
    assert_eq!(
        db.execute("DELETE FROM commit_proof WHERE sequence=?1", [PRIOR as i64])
            .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
    e.selector["value"]["lastCommit"] = initial["value"]["lastCommit"].clone();
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn complete_report_proofs_cannot_substitute_for_admission_of_the_other_run() {
    let e = with_runs(origins::other_run(), initial_runs(&[]), |_, _| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_fully_resealed_seed_cannot_share_another_runs_parent() {
    let mut runs = initial_runs(&[]);
    let mut peer = custody::owners::peer();
    peer.committed["state"]["parentSessionId"] =
        runs[0].1.committed["state"]["parentSessionId"].clone();
    runs.push((PEER_ADMIT, peer));
    let e = with_runs(vec![], runs, |_, _| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn an_earlier_seed_cannot_disappear_from_the_preparation_checkpoint() {
    let mut e = example(origins::other_run(), |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let p = &mut e.local.p;
    let retained = &mut p.inventory.as_mut().unwrap().retained;
    let row = retained.rows[0].entries.pop().unwrap();
    assert_eq!(row.run["runId"], custody::owners::PEER);
    retained.rows[1].offset -= 1;
    retained.index[0].entries.pop().unwrap();
    retained.index[1].offset -= 1;
    p.retained_usage.as_mut().unwrap().preparation.workspace -= retained_tests::size(&row);
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}
