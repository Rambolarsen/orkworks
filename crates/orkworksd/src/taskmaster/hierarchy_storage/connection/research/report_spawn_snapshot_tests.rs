//! The prepared assignment and a runtime attachment alone cannot prove
//! the original child start or the live task at publication.
use super::*;

const OWNER_TABLES: [&str; 4] = [
    "research_plan_controls",
    "research_task_controls",
    "research_launch_controls",
    "research_session_states",
];

#[test]
fn an_attachment_and_runtime_cannot_replace_the_original_controls() {
    let e = example(vec![], |_| {});
    for table in OWNER_TABLES {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        db.execute_batch(&format!("DROP TABLE {table}")).unwrap();
        assert!(!accepted(&e, &mut db), "missing {table}");
    }
}

#[test]
fn a_runtime_insertion_cannot_hide_a_missing_launch_transition() {
    for table in &OWNER_TABLES[1..] {
        let e = with_proofs(vec![], |seq, manifest| {
            if seq == H {
                let changes = manifest["changes"].as_array_mut().unwrap();
                let before = changes.len();
                changes.retain(|c| c["table"] != *table);
                assert_eq!(changes.len() + 1, before);
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "missing {table}");
    }
}

#[test]
fn the_successful_runtime_needs_the_actual_pending_run_and_balances() {
    for owner in ["run", "workspace", "control"] {
        let e = with_proofs(vec![], |seq, manifest| {
            if seq != H {
                return;
            }
            let change = manifest["changes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| {
                    if owner == "control" {
                        c["table"] == "research_run_controls"
                    } else {
                        c["key"]["owner"]["kind"] == owner
                            && c["key"]["resource"] == "child-control-retained-bytes"
                    }
                })
                .unwrap();
            assert_ne!(change["beforeDigest"], "e".repeat(64));
            change["beforeDigest"] = json!("e".repeat(64));
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{owner}");
    }
}

#[test]
fn the_spawn_intent_needs_its_own_direct_proof_and_excluded_link() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let proof = e.roots.remove(&SPAWN_INTENT).unwrap();
    assert!(!accepted(&e, &mut db));
    e.roots.insert(SPAWN_INTENT, proof);
    let original = e.spawn_intent.clone();
    for link in [
        e.local.p.commit.clone(),
        e.before.predecessor.clone(),
        e.proof_link(ALLOCATE),
        prior_predecessor(),
    ] {
        e.spawn_intent = link;
        assert!(!accepted(&e, &mut db));
    }
    e.spawn_intent = original;
    assert!(accepted(&e, &mut db));
}

#[test]
fn the_started_controls_and_the_prepared_controls_are_different_snapshots() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    for (table, row) in &e.owners {
        let link = if *table == "research_plan_controls" {
            APPROVE
        } else {
            H
        };
        assert_eq!(row["value"]["lastCommit"], e.proof_link(link));
    }
    assert_eq!(e.before.control.run, 15500);
    assert_eq!(e.before.control.workspace, 15500);
    assert_eq!(
        e.local.p.retained_usage.as_ref().unwrap().control.run,
        12518
    );
}

#[test]
fn an_intent_cannot_claim_success_or_skip_a_control_or_charge() {
    for at in [SPAWN_INTENT, H] {
        for owner in [
            "run",
            "workspace",
            "research_task_controls",
            "research_launch_controls",
            "claim",
        ] {
            let e = with_proofs(vec![], |seq, m| {
                if seq != at {
                    return;
                }
                if owner == "claim" {
                    m["claim"] = json!({"unexpected":true});
                    return;
                }
                let changes = m["changes"].as_array_mut().unwrap();
                let before = changes.len();
                changes.retain(|c| {
                    !(c["table"] == owner
                        || (c["key"]["resource"] == "child-control-retained-bytes"
                            && c["key"]["owner"]["kind"] == owner))
                });
                assert_eq!(changes.len() + 1, before);
            });
            assert!(e.local.verify().is_some());
            assert!(e.read(&mut Budget::new()).is_none(), "{at} {owner}");
        }
    }
}

#[test]
fn an_agreeing_pending_digest_cannot_replace_the_proposed_generation() {
    let mut pending = example(vec![], |_| {}).owners[2].1.clone();
    let body = &mut pending["value"]["body"];
    body["phase"] = json!("spawn-pending");
    body["spawnRuntime"]["launchGeneration"] = json!("1".repeat(64));
    let forged = super::super::super::super::insert(&pending);
    let e = with_proofs(vec![], |seq, m| {
        let field = match seq {
            SPAWN_INTENT => "afterDigest",
            H => "beforeDigest",
            _ => return,
        };
        let change = m["changes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["table"] == forged["table"])
            .unwrap();
        assert_ne!(change[field], forged["afterDigest"]);
        change[field] = forged["afterDigest"].clone();
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

// The SQL row, retained key and body, owner digest and successful
// manifest all agree. Only reconstruction from the original child can
// distinguish these same-size substitutions.
#[test]
fn matching_copies_cannot_change_the_original_child_start() {
    let original = example(vec![], |_| {});
    for (index, path, value) in [
        (1, "/taskVersion", json!(6)),
        (2, "/spawnRuntime/launchGeneration", json!("e".repeat(64))),
        (3, "/producerRevision", json!("3")),
        (3, "/runtime/attachmentDigest", json!("f".repeat(64))),
    ] {
        let (table, mut row) = original.owners[index].clone();
        let target = row["value"]["body"].pointer_mut(path).unwrap();
        assert_ne!(*target, value);
        *target = value;
        let effect = super::super::super::super::insert(&row);
        let mut e = with_proofs(vec![], |seq, m| {
            if seq == H {
                let change = m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["table"] == table)
                    .unwrap();
                change["afterDigest"] = effect["afterDigest"].clone();
            }
        });
        let stored = e.retained.rows[0]
            .entries
            .iter_mut()
            .find(|r| r.table == table)
            .unwrap();
        let size = retained_tests::size(stored);
        stored.committed["body"] = row["value"]["body"].clone();
        assert_eq!(retained_tests::size(stored), size);
        let entry = retained_tests::entry(stored);
        assert_eq!(entry.digest, effect["afterDigest"]);
        *e.retained.index[0]
            .entries
            .iter_mut()
            .find(|r| r.table == table)
            .unwrap() = entry;
        e.owners[index].1["value"]["body"] = row["value"]["body"].clone();
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{path}");
    }
}

#[test]
fn the_report_receipt_must_use_the_version_proven_by_the_start() {
    let (_, registry) = vectors();
    for version in [2, 6, 7, 8] {
        let mut rows = registry["registryComponents"].clone();
        rows["request"]["expectedTaskVersion"] = json!(version);
        let digest = domain("orkworks.research-report-request.v1", &rows["request"]).unwrap();
        let receipt = &mut rows["receiptRow"];
        receipt["table"] = json!("report_receipts");
        receipt["value"]["expectedTaskVersion"] = json!(version);
        receipt["value"]["requestDigest"] = json!(digest);
        let effect = super::super::super::super::insert(receipt);
        let mut e = example(vec![], |m| {
            let change = m["changes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["table"] == "report_receipts")
                .unwrap();
            assert_eq!(change["key"], effect["key"]);
            *change = effect.clone();
        });
        e.task_version = version;
        rows["receiptRow"]["value"]["lastCommit"] = e.after.predecessor.clone();
        e.local.rows["registry"]["receiptRow"]["value"] = rows["receiptRow"]["value"].clone();
        e.local.rows["registry"]["request"] = rows["request"].clone();
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            version == 7,
            "{version}"
        );
    }
}

#[test]
fn a_proof_gap_cannot_hide_a_second_write_of_the_pending_state() {
    // A peer's retained report requires a direct proof immediately before
    // the start. The gap before that proof leaves its before-image unknown.
    // Even a matching after-image would rewrite the publisher's history.
    let original = example(vec![], |_| {});
    for (at, table) in [
        (SPAWN_INTENT, "research_run_controls"),
        (SPAWN_INTENT, "research_task_controls"),
        (SPAWN_INTENT, "research_launch_controls"),
        (ATTACH, "research_session_states"),
    ] {
        let manifest: Value = serde_json::from_slice(&original.roots[&at]).unwrap();
        let mut extra = manifest["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| change["table"] == table)
            .unwrap()
            .clone();
        extra["beforeDigest"] = json!("f".repeat(64));
        let (mut e, prior) = origins::report_before_h(vec![], vec![extra], &[]);
        e.local.proofs.insert(PRIOR, canonical(&prior).unwrap());
        assert!(e.read(&mut Budget::new()).is_none(), "{table}");
    }
}

#[test]
fn resealing_both_sides_cannot_substitute_the_intent_charge() {
    for owner in ["run", "workspace"] {
        let e = with_proofs(vec![], |seq, manifest| {
            let field = match seq {
                SPAWN_INTENT => "afterDigest",
                H => "beforeDigest",
                _ => return,
            };
            let change = manifest["changes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| {
                    c["key"]["owner"]["kind"] == owner
                        && c["key"]["resource"] == "child-control-retained-bytes"
                })
                .unwrap();
            let row = json!({"table":"quota_usage","key":change["key"],
                "value":{"used":"13986","reserved":"0"}});
            let other = super::super::super::super::insert(&row);
            assert_ne!(change[field], other["afterDigest"]);
            change[field] = other["afterDigest"].clone();
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{owner}");
    }
}
