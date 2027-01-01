//! Compare the proposed changes with a separately supplied ordinary
//! startup and submission. No grant or live waiter is created here.
use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::VerifiedAssignment;
use rusqlite::Transaction;

fn original() -> VerifiedAssignment {
    // Use a second preparation, without copying the proposal's member.
    // The component vectors deliberately use a synthetic session ID.
    let p = example(vec![], |_| {}).local.p;
    p.into_verified().unwrap()
}

fn submit(
    e: &Example,
    h: &Transaction<'_>,
    assignment: &VerifiedAssignment,
    generation: &str,
    request: &[u8],
    budget: &mut Budget,
) -> Option<Binding> {
    e.with_publication(|p, local| {
        p.verify_submission(h, local, (assignment, generation), request, budget)
    })
}

#[test]
fn a_consistent_proposal_cannot_choose_the_reporting_launch_or_submitted_bytes() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let h = db.transaction().unwrap();
    let observed = original();
    let (_, components) = vectors();
    let registry = &components["registryComponents"];
    let request = canonical(&registry["request"]).unwrap();
    let launch = "d".repeat(64);
    let read = |generation: &str, bytes: &[u8]| {
        submit(&e, &h, &observed, generation, bytes, &mut Budget::new())
    };
    let result = read(&launch, &request).unwrap();
    assert_eq!(observed.startup.frozen_task, 2);
    assert_eq!(result.task_version, 7);
    assert_eq!(result.request, request);
    assert_eq!(
        result.response,
        canonical(&registry["receiptRow"]["value"]["response"]).unwrap()
    );
    assert!(
        read(&"e".repeat(64), &request).is_none(),
        "different launch"
    );
    assert!(
        read(&launch.to_uppercase(), &request).is_none(),
        "noncanonical generation"
    );
    assert!(read(&launch[..63], &request).is_none());
    for bytes in changed_submissions(&registry["request"]) {
        assert!(read(&launch, &bytes).is_none());
    }
}

#[test]
fn a_valid_assignment_from_another_preparation_is_not_this_attempt() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let h = db.transaction().unwrap();
    let other = example(origins::other_run(), |_| {});
    assert!(other.read(&mut Budget::new()).is_some());
    let crossed = other.local.p.into_verified().unwrap();
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let launch = "d".repeat(64);
    let observed = original();
    // The report stream and child ID agree. The other workspace history
    // at attachment gives that member a different preparation commitment.
    assert_eq!(observed.startup.child, crossed.startup.child);
    assert_eq!(observed.startup.run, crossed.startup.run);
    assert_eq!(observed.startup.reservation, crossed.startup.reservation);
    assert_ne!(
        observed.member["preparationCommit"],
        crossed.member["preparationCommit"]
    );
    assert!(submit(&e, &h, &observed, &launch, &request, &mut Budget::new()).is_some());
    assert!(submit(&e, &h, &crossed, &launch, &request, &mut Budget::new()).is_none());
}

#[test]
fn both_the_ordinary_member_and_its_startup_keys_must_match() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let h = db.transaction().unwrap();
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let launch = "d".repeat(64);
    let read = |assignment: &VerifiedAssignment| {
        submit(&e, &h, assignment, &launch, &request, &mut Budget::new())
    };
    assert!(read(&original()).is_some());
    // Hold the projected keys fixed while changing the member, and vice versa.
    for case in 0..14 {
        let mut observed = original();
        let s = &mut observed.startup;
        match case {
            0 => observed.member["extra"] = json!(true),
            1 => observed.member["preparationCommit"] = Value::Null,
            2 => observed.member["assignmentSourceDigest"] = json!("f".repeat(64)),
            3 => observed.member["attachmentId"] = json!("different"),
            4 => s.parent_generation[0] ^= 1,
            5 => s.sidecar[0] ^= 1,
            6 => s.definition[0] ^= 1,
            7 => s.context[0] ^= 1,
            8 => s.approval[0] ^= 1,
            9 => s.configuration[0] ^= 1,
            10 => s.frozen_task = 7,
            11 => s.destination[0] ^= 1,
            12 => s.allocation[0] ^= 1,
            _ => s.attachment[0] ^= 1,
        }
        assert!(read(&observed).is_none(), "case {case}");
    }
}

#[test]
fn a_later_reassessment_is_history_only() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let h = db.transaction().unwrap();
    let observed = original();
    let launch = "d".repeat(64);
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let read = |e: &Example| submit(e, &h, &observed, &launch, &request, &mut Budget::new());
    let changes = h.total_changes();
    let original = read(&e).unwrap();
    let later = reassess(&mut e.local);
    e.local.proofs.insert(LATER, later);
    assert_eq!(
        e.read_at(&h, &mut Budget::new()).unwrap().response,
        original.response
    );
    assert!(read(&e).is_none());
    assert_eq!(h.total_changes(), changes);
}

#[test]
fn a_matching_launch_and_request_cannot_replace_the_original_proofs() {
    let e = example(vec![], |_| {});
    let observed = original();
    let launch = "d".repeat(64);
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    for at in [ATTACH, SPAWN_INTENT, H] {
        let mut db = snapshot(&e);
        let h = db.transaction().unwrap();
        let check = || submit(&e, &h, &observed, &launch, &request, &mut Budget::new());
        assert!(check().is_some());
        assert_eq!(
            h.execute(
                "DELETE FROM main.commit_proof WHERE sequence=?1",
                [at as i64]
            )
            .unwrap(),
            1
        );
        assert!(check().is_none(), "missing proof {at}");
    }
}

#[test]
fn the_ordinary_observation_and_request_share_the_proposal_budget() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let h = db.transaction().unwrap();
    let observed = original();
    let launch = "d".repeat(64);
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let check = |budget: &mut Budget| submit(&e, &h, &observed, &launch, &request, budget);
    let mut baseline = Budget::new();
    e.read_at(&h, &mut baseline).unwrap();
    // Add the fixed generation, the ordinary member and the checked-in
    // request to the cost of the original proposal at the same snapshot.
    let extra = 64 + canonical(&observed.member).unwrap().len() + 1363;
    let mut exact = Budget::new();
    exact.charge(baseline.remaining_bytes() - extra).unwrap();
    for _ in 0..4096 - (proposal_observations() + 2) {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(check(&mut short).is_none());
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(check(&mut short).is_none());
    assert!(check(&mut exact).is_some());
    assert_eq!(exact.remaining_bytes(), 0);
    assert!(exact.observe().is_none());
}
