//! These owners have no rows in the independently assembled one-child
//! example. A missing table or an unsupported consumer invalidates the read.
use super::*;

// The mechanical fixture already supplies these nine tables.
const EXISTING: [&str; 9] = [
    "payloads",
    "pending_material",
    "candidate_work",
    "receipt_slots",
    "child_plan_approvals",
    "child_reservations",
    "child_allocations",
    "evaluation_artifact_streams",
    "artifact_read_debits",
];

// The rest of the named data families outside the active owner scans.
// Keep the fixture independent of the reader's choice of tables to probe.
pub(super) const ADDITIONAL: [&str; 21] = [
    "claim_proofs",
    "mutation_lookup",
    "child_control_inputs",
    "child_runtime_attachments",
    "child_run_controls",
    "child_plan_controls",
    "child_task_controls",
    "child_launch_controls",
    "child_session_states",
    "child_coordination_receipts",
    "child_recovery_decisions",
    "research_turn_completions",
    "research_coordination_receipts",
    "research_recovery_decisions",
    "research_summaries",
    "research_lifecycle_records",
    "research_reviews",
    "research_clarification_requests",
    "research_clarification_answers",
    "research_execution_plan_approvals",
    "research_execution_reservations",
];

#[test]
fn every_unsupported_owner_still_needs_a_real_table() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    for table in EXISTING.into_iter().chain(ADDITIONAL) {
        let at = db.transaction().unwrap();
        at.execute_batch(&format!("DROP TABLE main.{table}"))
            .unwrap();
        assert!(
            e.read_at(&at, &mut Budget::new()).is_none(),
            "missing {table}"
        );
    }
    assert!(accepted(&e, &mut db));
}

#[test]
fn unsupported_records_cannot_hide_behind_empty_logical_ranges() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    for table in EXISTING.into_iter().chain(ADDITIONAL) {
        let at = db.transaction().unwrap();
        // A physical occurrence alone defeats an empty range. No valid
        // key, owner, sequence or body predicate may filter it away.
        assert_eq!(
            at.execute(
                &format!("INSERT INTO main.{table} VALUES (x'01',x'02',x'03',0)"),
                []
            )
            .unwrap(),
            1
        );
        assert!(
            e.read_at(&at, &mut Budget::new()).is_none(),
            "occupied {table}"
        );
    }
    assert!(accepted(&e, &mut db));
}

fn extra(manifest: &mut Value, table: &str, key: Value) {
    manifest["changes"].as_array_mut().unwrap().push(json!({
        "table":table,"key":key,"beforeDigest":null,"afterDigest":"e".repeat(64)
    }));
}

#[test]
fn the_local_report_cannot_publish_an_extra_owner_effect() {
    let valid = example(vec![], |_| {});
    assert!(valid.read(&mut Budget::new()).is_some());
    for (table, key) in [
        ("candidate_work", json!({"id":"unrelated"})),
        (
            "quota_usage",
            json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},"resource":"reporting-receipt-bytes"}),
        ),
        ("objects", json!({"kind":"assignment-result","identity":{}})),
        ("dependencies", json!({"purpose":"review-input"})),
        ("store_header", json!(1)),
        ("commit_proof", json!(PUBLISH)),
        ("unknown_owner", json!("future")),
    ] {
        let e = example(vec![], |m| extra(m, table, key.clone()));
        assert_ne!(e.after.predecessor, valid.after.predecessor);
        assert!(e.local.verify().is_some(), "isolated selection for {table}");
        assert!(e.read(&mut Budget::new()).is_none(), "extra {table}");
    }
}

#[test]
fn a_direct_proof_cannot_insert_an_owner_missing_from_both_lookups() {
    for (seq, table) in [
        (SPAWN_INTENT, "research_reviews"),
        (H, "child_coordination_receipts"),
    ] {
        let e = with_proofs(vec![], |at, m| {
            if seq == at {
                extra(m, table, json!({"taskId":"outside"}));
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{table} at {seq}");
    }
}

#[test]
fn a_retained_owner_missing_from_sql_is_still_a_consumer() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    add_retained(
        &mut e.retained,
        prior("candidate_work", json!({"id":"pending"})),
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_empty_owner_needs_an_original_end_probe_in_both_directions() {
    for table in [
        "payloads",
        "receipt_slots",
        "artifact_read_debits",
        "evaluation_artifact_streams",
    ] {
        for owner in [true, false] {
            let mut e = example(vec![], |_| {});
            let ranges = &mut e.local.p.inventory.as_mut().unwrap().ranges;
            let pages = ranges.get_mut(table).unwrap();
            if owner {
                assert!(pages.owners.pop().unwrap().entries.is_empty());
            } else {
                pages.sources[0].offset = 1;
            }
            assert!(
                e.read(&mut Budget::new()).is_none(),
                "{table} owner={owner}"
            );
        }
    }
}

#[test]
fn a_shadow_or_view_cannot_hide_an_unsupported_owner() {
    let e = example(vec![], |_| {});
    for sql in [
        "DROP TABLE main.research_reviews;
         CREATE TEMP TABLE research_reviews AS SELECT * FROM main.objects WHERE 0",
        "ALTER TABLE main.child_run_controls RENAME TO hidden;
         CREATE VIEW child_run_controls AS SELECT * FROM hidden WHERE false",
        "DROP TABLE main.mutation_lookup;
         CREATE TABLE mutation_lookup(key BLOB PRIMARY KEY, value BLOB)",
    ] {
        let mut db = snapshot(&e);
        db.execute_batch(sql).unwrap();
        assert!(!accepted(&e, &mut db), "{sql}");
    }
}

#[test]
fn a_retained_key_without_a_known_owner_cannot_bypass_the_inventory() {
    for table in ["unknown_owner", "commit_proof", "store_header"] {
        let mut e = example(vec![], |_| {});
        add_retained(&mut e.retained, prior(table, json!("unexpected")));
        assert!(e.read(&mut Budget::new()).is_none(), "{table}");
    }
}

#[test]
fn a_separately_read_owner_cannot_also_claim_a_retained_key() {
    for table in ["quota_usage", "summary_state", "dependencies"] {
        let mut e = example(vec![], |_| {});
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        add_retained(&mut e.retained, prior(table, json!("unexpected")));
        assert!(!accepted(&e, &mut db), "{table}");
    }
}

#[test]
fn every_direct_change_through_the_snapshot_must_have_an_owner() {
    for table in ["unknown_owner", "store_header", "commit_proof"] {
        let e = with_proofs(vec![], |seq, m| {
            if seq == SPAWN_INTENT {
                extra(m, table, json!(1));
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{table}");
    }
}

#[test]
fn only_the_original_main_catalog_can_supply_the_owner_names() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    db.execute_batch(
        "CREATE TEMP TABLE unrelated(key BLOB);
         CREATE TEMP TABLE research_reviews AS SELECT * FROM main.research_task_controls;",
    )
    .unwrap();
    assert!(accepted(&e, &mut db));
    db.execute_batch(
        "CREATE TABLE main.unknown_owner AS SELECT * FROM main.research_task_controls;",
    )
    .unwrap();
    assert!(!accepted(&e, &mut db));
}
