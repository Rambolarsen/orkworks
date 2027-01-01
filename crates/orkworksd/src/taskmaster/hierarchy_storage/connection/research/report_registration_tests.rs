//! The workspace profile must be present and have its own original insertion.
use super::super::super::super::insert as insertion_of;
use super::*;

// The logical list follows the catalog enumeration, including both
// execution additions. No names come from the tables the reader probes.
pub(in super::super) fn row() -> Value {
    let profile = "retained-file-research-v1";
    let names = [
        "research-source-capture",
        "research-source-scope",
        "research-source-configuration",
        "research-source-plan",
        "research-source-evidence",
        "research-assignment-source",
        "research-review-input",
        "research-execution-plan",
        "research-execution-assignment-source",
        "research_plan_approvals",
        "research_reservations",
        "research_allocations",
        "research_attachments",
        "research_control_inputs",
        "research_runtime_attachments",
        "research_run_controls",
        "research_plan_controls",
        "research_task_controls",
        "research_launch_controls",
        "research_session_states",
        "research_collections",
        "research_expectations",
        "research_turn_completions",
        "research_coordination_receipts",
        "research_recovery_decisions",
        "research_lifecycle_state",
        "research_summaries",
        "research_lifecycle_records",
        "research_reviews",
        "research_clarification_requests",
        "research_clarification_answers",
        "research_execution_plan_approvals",
        "research_preparation_authorizations",
        "research_execution_reservations",
        "report_heads",
        "report_receipts",
    ];
    json!({"table":"profile_registrations", "key":{"profile":profile},
           "value":{"profile":profile,"families":names.as_slice()}})
}

fn write(db: &Connection, mut registration: Value, origin: &Value) {
    registration["value"]["admittedBy"] = origin.clone();
    insert(
        db,
        "profile_registrations",
        &canonical(&registration["key"]).unwrap(),
        &canonical(&registration["value"]).unwrap(),
        origin,
    );
}

pub(super) fn seed(db: &Connection, e: &Example) {
    if !e.initializer.is_empty() {
        write(db, row(), &e.proof_link(1));
    }
}

#[test]
fn an_otherwise_complete_catalog_is_not_proof_of_registration() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute_batch("DROP TABLE main.profile_registrations")
        .unwrap();
    assert!(!accepted(&e, &mut db));
}

#[test]
fn initialization_must_include_the_registration_among_its_effects() {
    let e = with_proofs(vec![], |seq, m| {
        if seq == 1 {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .retain(|c| c["table"] != "profile_registrations");
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

// Recompute every link from the modified initializer. The corresponding
// physical row has to pass the profile check independently of the digest.
fn resealed(registration: &Value) -> Example {
    with_proofs(vec![], |seq, m| {
        if seq == 1 {
            assert_eq!(m["changes"][0], insertion_of(&row()));
            m["changes"][0] = insertion_of(registration);
        }
    })
}

fn replace(db: &Connection, registration: Value, origin: &Value) {
    assert_eq!(
        db.execute("DELETE FROM main.profile_registrations", [])
            .unwrap(),
        1
    );
    write(db, registration, origin);
}

#[test]
fn the_initializer_commits_the_original_order_of_the_complete_list() {
    let mut reordered = row();
    reordered["value"]["families"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let e = resealed(&reordered);
    let mut db = snapshot(&e);
    assert!(!accepted(&e, &mut db));
    replace(&db, reordered, &e.proof_link(1));
    assert!(accepted(&e, &mut db));
}

fn accepts_resealed(registration: Value) -> bool {
    let e = resealed(&registration);
    let mut db = snapshot(&e);
    replace(&db, registration, &e.proof_link(1));
    accepted(&e, &mut db)
}

#[test]
fn even_a_resealed_list_needs_every_name_once_including_empty_families() {
    let original = row();
    let names = original["value"]["families"].as_array().unwrap();
    assert_eq!(names.len(), 36);
    for (i, name) in names.iter().enumerate() {
        let mut changed = original.clone();
        // Keep the length and all but one required name.
        changed["value"]["families"][i] = names[(i + 1) % names.len()].clone();
        assert!(!accepts_resealed(changed), "missing {name}");
    }
    for case in 0..5 {
        let mut changed = original.clone();
        let list = changed["value"]["families"].as_array_mut().unwrap();
        match case {
            0 => {
                list.pop();
            }
            1 => list.push(json!("future")),
            2 => list[0] = json!("research_objects"),
            3 => list[0] = json!("report-retained-bytes"),
            _ => list[0] = Value::Null,
        }
        assert!(!accepts_resealed(changed), "list case {case}");
    }
}

#[test]
fn the_profile_key_and_committed_body_are_closed() {
    for case in 0..6 {
        let mut changed = row();
        match case {
            0 => changed["key"]["profile"] = json!("other"),
            1 => changed["value"]["profile"] = json!("other"),
            2 => {
                changed["key"]["profile"] = json!("other");
                changed["value"]["profile"] = json!("other");
            }
            3 => changed["key"]["extra"] = json!(false),
            4 => changed["value"]["extra"] = json!(false),
            _ => changed["value"]["families"] = json!({}),
        }
        assert!(!accepts_resealed(changed), "profile case {case}");
    }
}

#[test]
fn a_registration_requires_its_own_outer_link_and_sequence() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let first = e.proof_link(1);
    for case in 0..10 {
        let h = db.transaction().unwrap();
        let mut origin = first.clone();
        match case {
            0 => origin["changeDigest"] = json!("f".repeat(64)),
            1 => origin["storageEpoch"] = json!("b".repeat(64)),
            2 => origin = e.proof_link(ADMIT),
            3 => origin["extra"] = json!(true),
            4 => {
                h.execute("UPDATE main.profile_registrations SET sequence=2", [])
                    .unwrap();
            }
            5 => {
                h.execute(
                    "UPDATE main.profile_registrations SET last_commit=x'7b7d'",
                    [],
                )
                .unwrap();
            }
            6 => {
                h.execute("DELETE FROM main.profile_registrations", [])
                    .unwrap();
            }
            7 => {
                let mut extra = row();
                extra["key"]["profile"] = json!("another");
                write(&h, extra, &first);
            }
            _ => {
                let mut body = row()["value"].take();
                body["lastCommit"] = first.clone();
                if case == 9 {
                    body["admittedBy"] = first.clone();
                }
                h.execute(
                    "UPDATE main.profile_registrations SET value=?1",
                    [canonical(&body).unwrap()],
                )
                .unwrap();
            }
        }
        if case < 4 {
            assert_ne!(origin, first);
            replace(&h, row(), &origin);
        }
        assert!(
            e.read_at(&h, &mut Budget::new()).is_none(),
            "link case {case}"
        );
    }
}

#[test]
fn later_balances_do_not_retire_the_original_registration_proof() {
    let mut e = example(origins::other_run(), |_| {});
    assert!(e
        .origins
        .iter()
        .all(|(_, v)| v["lastCommit"]["commitSequence"] != "1"));
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let proof = std::mem::take(&mut e.initializer);
    assert!(!accepted(&e, &mut db));
    e.initializer = proof;
    assert_eq!(
        db.execute("DELETE FROM main.commit_proof WHERE sequence=1", [])
            .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_later_direct_proof_cannot_claim_a_second_registration() {
    let e = after_start(|m| {
        m["changes"]
            .as_array_mut()
            .unwrap()
            .push(insertion_of(&row()));
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn publication_and_reassessment_both_preserve_the_complete_original_row() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let h = before.transaction().unwrap();
    let mut db = stored::published(&e);
    for later in [false, true] {
        if later {
            retained::assess(&mut e, &db, |_| {});
        }
        let check = if later { retained::read } else { stored::check };
        let first = e.proof_link(1);
        for case in 0..5 {
            let current = db.transaction().unwrap();
            match case {
                0 => {
                    current
                        .execute("DELETE FROM main.profile_registrations", [])
                        .unwrap();
                }
                1 => replace(&current, row(), &e.local.view.predecessor),
                2 => {
                    let mut list = row();
                    list["value"]["families"].as_array_mut().unwrap().reverse();
                    replace(&current, list, &first);
                }
                3 => {
                    current
                        .execute("DELETE FROM main.commit_proof WHERE sequence=1", [])
                        .unwrap();
                }
                _ => (),
            }
            let writes = current.total_changes();
            assert_eq!(
                check(&e, &h, &current, &mut Budget::new()).is_some(),
                case == 4,
                "later={later} case={case}"
            );
            assert_eq!(current.total_changes(), writes);
        }
    }
}
