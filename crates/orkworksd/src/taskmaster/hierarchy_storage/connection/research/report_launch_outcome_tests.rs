//! Each original launch command owns a distinct set of changes. Reseal
//! the affected proofs, links and SQLite snapshots together.
use super::*;

const STEPS: [u64; 9] = [
    START,
    PLAN,
    APPROVE,
    RESERVE,
    INTENT,
    ALLOCATE,
    ATTACH,
    SPAWN_INTENT,
    H,
];

fn proof(e: &Example, seq: u64) -> Value {
    let bytes = e.roots.get(&seq).unwrap_or_else(|| &e.local.proofs[&seq]);
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn a_launch_command_cannot_also_change_an_unrelated_assignment_balance() {
    let clean = example(vec![], |_| {});
    assert!(clean.read(&mut Budget::new()).is_some());
    // This real assignment charge succeeds at its own commit in the
    // admission tests. Keep both the stored row and its link consistent.
    let (key, body, charge) = admissions::assignment_charge(&clean);
    let mut accepted = Vec::new();
    for at in STEPS {
        let mut e = with_proofs(vec![], |seq, m| {
            if seq != at {
                return;
            }
            let changes = m["changes"].as_array_mut().unwrap();
            changes.push(charge.clone());
            changes.sort_by_cached_key(|c| (c["table"].to_string(), canonical(&c["key"]).unwrap()));
        });
        let old = e
            .admissions
            .stored
            .insert(("quota_usage", key.clone()), (at, body.clone()));
        assert_eq!(old, Some((ADMIT, json!({"used":"0","reserved":"0"}))));
        assert_ne!(e.proof_link(at), clean.proof_link(at));
        if e.read(&mut Budget::new()).is_some() {
            accepted.push(at);
        }
    }
    assert!(accepted.is_empty(), "accepted extra writes at {accepted:?}");
}

#[test]
fn a_complete_peer_report_still_cannot_be_part_of_the_child_start() {
    let good = example(origins::other_run(), |_| {});
    assert_eq!(
        good.local.rows["run"]["value"]["lastCommit"],
        good.proof_link(EARLY_START)
    );
    assert!(good.read(&mut Budget::new()).is_some());

    let rows = origins::other_run();
    let runs = initial_runs(&rows);
    let e = with_start(rows, runs, H, |_, _| {}, |_, _| {});
    let changes = proof(&e, H);
    let at = changes["changes"].as_array().unwrap();
    assert!(at.iter().any(|c| c["table"] == "report_receipts"));
    assert!(at
        .iter()
        .any(|c| c["table"] == "research_runtime_attachments"));
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn parent_and_launch_proofs_cannot_use_labels_reserved_for_other_operations() {
    // The fixture has no executable launch labels. A label already owned
    // by a different operation must still fail after the proof is resealed.
    for (at, label) in [
        (START, "report-publication"),
        (START, "child-source-attach"),
        (PLAN, "child-source-propose"),
        (PLAN, "evaluation-write"),
        (APPROVE, "child-source-plan-approve"),
        (RESERVE, "child-source-reserve"),
        (INTENT, "hierarchy-storage-journal"),
        (ALLOCATE, "child-source-allocate"),
        (SPAWN_INTENT, "subject-preparation"),
        (H, "root-draft-prepare"),
    ] {
        let e = with_proofs(vec![], |seq, m| {
            if at == seq {
                m["commandKind"] = json!(label);
            }
        });
        assert_eq!(proof(&e, at)["commandKind"], label);
        assert!(e.read(&mut Budget::new()).is_none(), "{at} as {label}");
    }
}

#[test]
fn a_peer_can_change_the_workspace_charge_between_parent_start_and_proposal() {
    let clean = example(origins::other_run(), |_| {});
    assert!(clean.read(&mut Budget::new()).is_some());
    let control = |change: &Value| {
        change["key"]["owner"]["kind"] == "workspace"
            && change["key"]["resource"] == "child-control-retained-bytes"
    };
    let charge = |at| {
        proof(&clean, at)["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| control(c))
            .unwrap()
            .clone()
    };
    let after = charge(START)["afterDigest"].clone();
    assert_eq!(after, charge(PEER_ADMIT)["beforeDigest"]);
    assert_ne!(after, charge(PLAN)["beforeDigest"]);
    // Neither transition may reuse the other's workspace balance.
    for at in [START, PLAN] {
        let altered = with_proofs(origins::other_run(), |seq, m| {
            if at == seq {
                let changes = m["changes"].as_array_mut().unwrap();
                let entry = changes.iter_mut().find(|c| control(c)).unwrap();
                if at == PLAN {
                    entry["beforeDigest"] = after.clone();
                } else {
                    entry["afterDigest"] = charge(PLAN)["beforeDigest"].clone();
                }
            }
        });
        assert!(altered.read(&mut Budget::new()).is_none(), "at {at}");
    }
}

#[test]
fn a_peer_start_cannot_advance_the_publisher_before_its_proposal() {
    let clean = example(origins::other_run(), |_| {});
    let startup = proof(&clean, START);
    let mut accepted = Vec::new();
    let effects: Vec<_> = startup["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| {
            change["table"] == "research_run_controls"
                || (change["key"]["owner"]["kind"] == "run"
                    && change["key"]["resource"] == "child-control-retained-bytes")
        })
        .collect();
    assert_eq!(effects.len(), 2);
    for change in effects {
        let mut extra = change.clone();
        extra["beforeDigest"] = change["afterDigest"].clone();
        extra["afterDigest"] = json!("e".repeat(64));
        let altered = with_proofs(origins::other_run(), |seq, m| {
            if seq == PEER_START {
                m["changes"].as_array_mut().unwrap().push(extra.clone());
            }
        });
        assert!(altered.local.verify().is_some());
        assert_ne!(clean.proof_link(PEER_START), altered.proof_link(PEER_START));
        if altered.read(&mut Budget::new()).is_some() {
            accepted.push(change["table"].clone());
        }
    }
    assert!(accepted.is_empty(), "peer changed {accepted:?}");
}

// A different launch generation has exactly the right cost. Rebuild both
// manifests and test the real SQL comparisons at C and again after D.
#[test]
fn later_assessment_cannot_repair_a_substituted_parent_at_startup() {
    use super::super::super::super::insert as insertion_of;
    let (prefix, _) = vectors();
    let mut run = prefix["views"][0]["rows"][0].clone();
    run["value"]["body"]["runVersion"] = json!(2);
    run["value"]["body"]["parentRuntime"] = prefix["inputs"][0]["value"]["producer"].clone();
    let original = canonical(&run).unwrap();
    for changed in [false, true] {
        if changed {
            run["value"]["body"]["parentRuntime"]["launchGeneration"] = json!("9".repeat(64));
            let different = canonical(&run).unwrap();
            assert_ne!(different, original);
            assert_eq!(different.len(), original.len());
        }
        let digest = insertion_of(&run)["afterDigest"].clone();
        let mut e = with_proofs(vec![], |at, m| {
            let field = match at {
                START => "afterDigest",
                PLAN => "beforeDigest",
                _ => return,
            };
            let changes = m["changes"].as_array_mut().unwrap();
            let entry = changes
                .iter_mut()
                .find(|c| c["table"] == "research_run_controls")
                .unwrap();
            assert_eq!(entry[field] != digest, changed);
            entry[field] = digest.clone();
        });
        assert!(e.local.verify().is_some());
        let mut prior = snapshot(&e);
        let h = prior.transaction().unwrap();
        let mut db = stored::published(&e);
        let at_c = stored::check(&e, &h, &db.transaction().unwrap(), &mut Budget::new());
        assert_eq!(at_c.is_some(), !changed);
        retained::assess(&mut e, &db, |_| {});
        let d = db.transaction().unwrap();
        let writes = d.total_changes();
        for _ in 0..2 {
            let result = retained::read(&e, &h, &d, &mut Budget::new());
            assert_eq!(result.is_some(), !changed);
            assert_eq!(d.total_changes(), writes);
        }
    }
}
