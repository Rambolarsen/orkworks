//! Historical launch evidence for one child. A valid attachment and a
//! current report cannot substitute for the original approval or allocation.
use super::*;

const SOURCES: [&str; 3] = [
    "research_plan_approvals",
    "research_reservations",
    "research_allocations",
];

#[test]
fn a_prepared_child_still_needs_all_three_physical_source_families() {
    let e = example(vec![], |_| {});
    for table in SOURCES {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        db.execute_batch(&format!("DROP TABLE main.{table}"))
            .unwrap();
        assert!(!accepted(&e, &mut db), "missing {table}");
    }
}

#[test]
fn the_direct_proof_of_each_launch_step_is_required() {
    let e = example(vec![], |_| {});
    for at in [START, PLAN, APPROVE, RESERVE, INTENT, ALLOCATE] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        assert_eq!(
            db.execute(
                "DELETE FROM main.commit_proof WHERE sequence=?1",
                [at as i64]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "missing proof at {at}");
    }
}

#[test]
fn a_valid_attachment_cannot_supply_the_missing_control_origins() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    e.local.p.history.control_origins.clear();
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_observed_allocation_does_not_prove_which_intent_preceded_it() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let digest = &mut e.local.p.history.allocation_intent["changeDigest"];
    assert_ne!(*digest, "f".repeat(64));
    *digest = json!("f".repeat(64));
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_original_run_before_each_transition_must_match_its_proof() {
    for index in 0..3 {
        let mut e = example(vec![], |_| {});
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        e.local.p.history.run_before[index]["state"] = json!("blocked");
        assert!(!accepted(&e, &mut db), "step {index}");
    }
}

fn originals(e: &Example) -> [(&'static str, &Value); 3] {
    let p = &e.local.p;
    [
        (SOURCES[0], &p.approved.key),
        (SOURCES[1], &p.reservation_key),
        (SOURCES[2], &p.allocation_key),
    ]
}

#[test]
fn each_original_key_body_and_link_must_match_the_physical_snapshot() {
    let e = example(vec![], |_| {});
    for (table, key) in originals(&e) {
        for case in 0..4 {
            let mut db = snapshot(&e);
            let key_bytes = canonical(key).unwrap();
            match case {
                0 => assert_eq!(
                    db.execute(
                        &format!("DELETE FROM main.{table} WHERE key=?1"),
                        [key_bytes]
                    )
                    .unwrap(),
                    1
                ),
                1 => evidence::replace(&db, table, key, |v| v["body"]["schemaVersion"] = json!(2)),
                2 => assert_eq!(
                    db.execute(
                        &format!("UPDATE main.{table} SET last_commit=?1 WHERE key=?2"),
                        (canonical(&e.local.p.commit).unwrap(), key_bytes)
                    )
                    .unwrap(),
                    1
                ),
                _ => assert_eq!(
                    db.execute(
                        &format!("UPDATE main.{table} SET sequence=sequence+1 WHERE key=?1"),
                        [key_bytes]
                    )
                    .unwrap(),
                    1
                ),
            }
            assert!(!accepted(&e, &mut db), "{table} case {case}");
        }
    }
}

#[test]
fn the_excluded_approval_receipt_link_is_a_second_required_copy() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let p = &e.local.p;
    assert!(accepted(&e, &mut db));
    evidence::replace(&db, SOURCES[0], &p.approved.key, |v| {
        let link = &mut v["receipt"]["commit"];
        assert_eq!(
            canonical(link).unwrap().len(),
            canonical(&p.reservation_commit).unwrap().len()
        );
        *link = p.reservation_commit.clone();
    });
    assert!(!accepted(&e, &mut db));
}

fn manifest(e: &Example, at: u64) -> Value {
    let bytes = e
        .roots
        .get(&at)
        .or_else(|| e.local.proofs.get(&at))
        .unwrap();
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn published_examples_pin_the_original_sources_and_both_charges() {
    let e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    assert_eq!(
        e.local.p.retained_usage.as_ref().unwrap().control.run,
        12518
    );
    for (at, table, digest, total) in [
        (
            PLAN,
            "research_objects",
            "e68ca2788a4a9010296293f1d211f7b9cb2b13046ef4cd2c82bd8715161d7796",
            2016,
        ),
        (
            APPROVE,
            SOURCES[0],
            "aedf5e95ced10520ec63148ad56170d84ea88e8b0aca98f45790f3651ba84986",
            3416,
        ),
        (
            RESERVE,
            SOURCES[1],
            "e877d2fd87474edb268541f44c2bb382c03c990c67ec135c3c60381f83f48165",
            4784,
        ),
        (
            ALLOCATE,
            SOURCES[2],
            "5eeacb7bfab41a6d4325da3cb1983f8954c71a50171b1ab52589d65770622e96",
            6726,
        ),
    ] {
        let manifest = manifest(&e, at);
        let changes = manifest["changes"].as_array().unwrap();
        let source = changes.iter().find(|c| c["table"] == table).unwrap();
        assert!(source["beforeDigest"].is_null());
        assert_eq!(source["afterDigest"], digest);
        for owner in ["run", "workspace"] {
            let effect = changes
                .iter()
                .find(|c| {
                    c["key"]["resource"] == "child-source-retained-bytes"
                        && c["key"]["owner"]["kind"] == owner
                })
                .unwrap();
            let body = json!({"used":total.to_string(),"reserved":"0"});
            let row = json!({"table":"quota_usage","key":effect["key"],"body":body});
            assert_eq!(
                effect["afterDigest"],
                domain("orkworks.hierarchy-storage-row.v7", &row).unwrap()
            );
        }
    }
}

#[test]
fn a_resealed_proof_cannot_omit_a_source_control_or_charge() {
    let e = example(vec![], |_| {});
    for at in [START, PLAN, APPROVE, RESERVE, INTENT, ALLOCATE] {
        let manifest = manifest(&e, at);
        for change in manifest["changes"].as_array().unwrap() {
            let altered = with_proofs(vec![], |seq, m| {
                if at == seq {
                    let changes = m["changes"].as_array_mut().unwrap();
                    let i = changes.iter().position(|c| c == change).unwrap();
                    changes.remove(i);
                }
            });
            assert!(
                altered.read(&mut Budget::new()).is_none(),
                "at {at} lost {change}"
            );
        }
    }
}

#[test]
fn the_proposal_must_advance_the_run_to_the_pending_plan() {
    for remove in [true, false] {
        let altered = with_proofs(vec![], |seq, m| {
            if seq == PLAN {
                let changes = m["changes"].as_array_mut().unwrap();
                let i = changes
                    .iter()
                    .position(|c| c["table"] == "research_run_controls")
                    .unwrap();
                if remove {
                    changes.remove(i);
                } else {
                    changes[i]["beforeDigest"] = Value::Null;
                }
            }
        });
        assert!(altered.local.verify().is_some());
        assert!(
            altered.read(&mut Budget::new()).is_none(),
            "removed {remove}"
        );
    }
}

#[test]
fn a_resealed_launch_effect_cannot_introduce_a_claim() {
    for at in [START, PLAN, APPROVE, RESERVE, INTENT, ALLOCATE] {
        let altered = with_proofs(vec![], |seq, m| {
            if at == seq {
                m["claim"] = json!({"different":true});
            }
        });
        assert!(altered.read(&mut Budget::new()).is_none(), "at {at}");
    }
}

// Rewrite both sides of one intermediate state and reseal the history.
// Adjacency alone cannot establish what either step actually stored.
fn substituted(first: u64, next: u64, matches: impl Fn(&Value) -> bool) -> Example {
    with_proofs(vec![], |seq, m| {
        let field = if seq == first {
            "afterDigest"
        } else if seq == next {
            "beforeDigest"
        } else {
            return;
        };
        let changes = m["changes"].as_array_mut().unwrap();
        let change = changes.iter_mut().find(|c| matches(c)).unwrap();
        change[field] = json!("e".repeat(64));
    })
}

#[test]
fn a_resealed_transition_must_match_each_original_control_body() {
    for (first, next, table) in [
        (START, PLAN, "research_run_controls"),
        (PLAN, APPROVE, "research_plan_controls"),
        (APPROVE, RESERVE, "research_run_controls"),
        (RESERVE, INTENT, "research_task_controls"),
        (INTENT, ALLOCATE, "research_launch_controls"),
    ] {
        let altered = substituted(first, next, |c| c["table"] == table);
        assert!(altered.read(&mut Budget::new()).is_none(), "{table}");
    }
}

fn check_charges(resource: &str, steps: &[u64]) {
    for pair in steps.windows(2) {
        for owner in ["run", "workspace"] {
            let altered = substituted(pair[0], pair[1], |c| {
                c["key"]["owner"]["kind"] == owner && c["key"]["resource"] == resource
            });
            assert!(altered.local.verify().is_some());
            assert!(
                altered.read(&mut Budget::new()).is_none(),
                "{owner} {resource} after {}",
                pair[0]
            );
        }
    }
}

#[test]
fn agreeing_adjacent_digests_cannot_change_an_original_source_charge() {
    check_charges(
        "child-source-retained-bytes",
        &[PLAN, APPROVE, RESERVE, ALLOCATE],
    );
}

#[test]
fn agreeing_adjacent_digests_cannot_substitute_an_intermediate_control_total() {
    check_charges(
        "child-control-retained-bytes",
        &[START, PLAN, APPROVE, RESERVE, INTENT, ALLOCATE],
    );
}

#[test]
fn a_second_launch_source_needs_its_own_provenance() {
    let e = example(vec![], |_| {});
    let p = &e.local.p;
    for (table, key) in originals(&e) {
        let mut other = key.clone();
        let mut db = snapshot(&e);
        let field = match table {
            "research_plan_approvals" => "approvalId",
            "research_reservations" => "taskId",
            _ => "reservationId",
        };
        assert!(other[field].is_string());
        other[field] = json!("unrelated");
        let raw: Vec<u8> = db
            .query_row(
                &format!("SELECT value FROM main.{table} WHERE key=?1"),
                [canonical(key).unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        insert(&db, table, &canonical(&other).unwrap(), &raw, &p.commit);
        assert!(!accepted(&e, &mut db), "extra physical {table}");
        let extra = with_proofs(vec![], |seq, m| {
            if seq == INTENT {
                m["changes"].as_array_mut().unwrap().push(json!({
                    "table":table,"key":other,"beforeDigest":null,"afterDigest":"f".repeat(64)
                }));
            }
        });
        assert!(
            extra.read(&mut Budget::new()).is_none(),
            "extra proof {table}"
        );
    }
}
