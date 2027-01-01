//! Each original launch command owns a distinct set of changes. Reseal
//! the affected proofs, links and SQLite snapshots together.
use super::*;

const STEPS: [u64; 8] = [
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
