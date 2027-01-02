//! Compare the proposed changes with a separately supplied ordinary
//! startup and submission. Only the disposable peer supplies a waiter.
use super::*;
use crate::session_application::research_bridge::start::{simulate, ReportSource};
use crate::taskmaster::hierarchy_storage::connection::research::{
    first_report_codec::publication::Submission, VerifiedAssignment,
};
use rusqlite::Transaction;

#[path = "report_attempt_history_tests.rs"]
mod history;
#[path = "report_settlement_tests.rs"]
mod settlement;

fn with_submission<T>(check: impl FnOnce(Submission<'_>) -> T) -> T {
    let assignment = original();
    let launch = "d".repeat(64);
    let session = canonical(&current_session()).unwrap();
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    check(Submission {
        source: ReportSource::fixture(&assignment, &launch, &session),
        request: &request,
    })
}

fn original() -> VerifiedAssignment {
    // Use a second preparation, without copying the proposal's member.
    // The component vectors deliberately use a synthetic session ID.
    let p = example(vec![], |_| {}).local.p;
    p.into_verified().unwrap()
}

// The ordinary side supplies the body, without hierarchy-owned commit
// links. Read it independently of the proposal and both SQL snapshots.
fn current_session() -> Value {
    let (prefix, _) = vectors();
    let session = &prefix["views"][2]["rows"][4];
    assert_eq!(prefix["views"][2]["id"], "before-selection");
    assert_eq!(session["table"], "research_session_states");
    session["value"]["body"].clone()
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
        let session = canonical(&current_session()).unwrap();
        p.verify_submission(
            h,
            local,
            Submission {
                source: ReportSource::fixture(assignment, generation, &session),
                request,
            },
            budget,
        )
    })
}

#[test]
fn confirmed_session_matches_the_independent_started_prefix() {
    let assignment = original();
    let launch = "d".repeat(64);
    let session = assignment.started_session(&launch).unwrap();
    assert_eq!(session.as_ref(), canonical(&current_session()).unwrap());
    assert_ne!(
        assignment.started_session(&"e".repeat(64)).unwrap(),
        session
    );
    for invalid in [
        launch.to_uppercase(),
        launch[..63].to_owned(),
        "z".repeat(64),
    ] {
        assert!(assignment.started_session(&invalid).is_none());
    }
}

#[tokio::test]
async fn an_open_waiter_for_a_different_child_cannot_claim_either_snapshot() {
    let mut owner = None;
    let mut peer = simulate(|start| {
        owner = start.report_revoker();
        Some(())
    })
    .await
    .unwrap();
    let owner = owner.unwrap();
    let _waiter = peer.start_waiter();
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut published = stored::published(&e);
    let h = prior.transaction().unwrap();
    let c = published.transaction().unwrap();
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let changes = (h.total_changes(), c.total_changes());
    let matching = original();
    let launch = "d".repeat(64);
    let body = matching.started_session(&launch).unwrap();
    let read = |source: ReportSource<'_>, stored: bool| {
        let child = Submission {
            source,
            request: &request,
        };
        e.with_publication(|p, local| {
            if stored {
                p.verify_stored_submission(&h, &c, local, child, &mut Budget::new())
            } else {
                p.verify_submission(&h, local, child, &mut Budget::new())
            }
        })
    };
    for stored in [false, true] {
        let fixture = ReportSource::fixture(&matching, &launch, &body);
        assert_eq!(read(fixture, stored).unwrap().request, request);
        peer.observe_report(|mut observed| {
            let source = observed.source(&owner)?;
            assert!(read(source, stored).is_none());
            Some(())
        })
        .await
        .unwrap();
    }
    assert_eq!((h.total_changes(), c.total_changes()), changes);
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
    // Count the ordinary member and generation, independent session body
    // and request in addition to the proposal at the same snapshot.
    let extra = 64 + canonical(&observed.member).unwrap().len() + 1488 + 1363;
    let mut exact = Budget::new();
    exact.charge(baseline.remaining_bytes() - extra).unwrap();
    for _ in 0..4096 - (proposal_observations() + 3) {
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

#[test]
fn the_current_ordinary_session_must_agree_with_the_started_child_at_h() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let mut published = stored::published(&e);
    let h = db.transaction().unwrap();
    let c = published.transaction().unwrap();
    let observed = original();
    let launch = "d".repeat(64);
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let read = |session: &[u8], stored: bool| {
        e.with_publication(|p, local| {
            let child = Submission {
                source: ReportSource::fixture(&observed, &launch, session),
                request: &request,
            };
            if stored {
                p.verify_stored_submission(&h, &c, local, child, &mut Budget::new())
            } else {
                p.verify_submission(&h, local, child, &mut Budget::new())
            }
        })
    };
    let current = current_session();
    let bytes = canonical(&current).unwrap();
    assert_eq!(current["producerRevision"], "2");
    assert_eq!(bytes.len(), 1488);
    assert_eq!(read(&bytes, true).unwrap().request, request);
    for (pointer, replacement) in [
        ("/producerRevision", json!("1")),
        ("/producerRevision", json!("3")),
        ("/producerRevision", json!(2)),
        ("/state", json!("terminal")),
        ("/attachmentId", json!("another")),
        ("/assignmentIdentity/taskVersion", json!(7)),
        ("/reservation/reservationDigest", json!("a".repeat(64))),
        ("/sessionId", json!("another")),
        ("/runtime/launchGeneration", json!("e".repeat(64))),
        ("/runtime/sidecarGeneration", json!("f".repeat(64))),
        ("/runtime/attachmentDigest", json!("a".repeat(64))),
        ("/runtime", Value::Null),
    ] {
        let mut other = current.clone();
        *other.pointer_mut(pointer).unwrap() = replacement;
        assert_ne!(other, current, "{pointer}");
        let changed = canonical(&other).unwrap();
        assert!(read(&changed, false).is_none(), "proposal {pointer}");
        assert!(read(&changed, true).is_none(), "stored {pointer}");
    }
    let mut extended = current;
    extended["extra"] = json!(true);
    for invalid in [
        vec![],
        canonical(&extended).unwrap(),
        [bytes.as_slice(), b" "].concat(),
        vec![b' '; 16385],
    ] {
        assert!(read(&invalid, false).is_none());
    }
    assert!(read(&bytes, false).is_some());
}

#[test]
fn a_stored_report_and_an_ordinary_submission_must_describe_one_attempt() {
    let mut e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut published = stored::published(&e);
    let h = prior.transaction().unwrap();
    let c = published.transaction().unwrap();
    let observed = original();
    let other = example(origins::other_run(), |_| {})
        .local
        .p
        .into_verified()
        .unwrap();
    let launch = "d".repeat(64);
    let session = canonical(&current_session()).unwrap();
    let request = &vectors().1["registryComponents"]["request"];
    let bytes = canonical(request).unwrap();
    let read = |e: &Example, assignment: &VerifiedAssignment, generation: &str, request: &[u8]| {
        let child = Submission {
            source: ReportSource::fixture(assignment, generation, &session),
            request,
        };
        e.with_publication(|p, local| {
            p.verify_stored_submission(&h, &c, local, child, &mut Budget::new())
        })
    };
    let original = read(&e, &observed, &launch, &bytes).unwrap();
    assert!(read(&e, &other, &launch, &bytes).is_none());
    assert!(read(&e, &observed, &"e".repeat(64), &bytes).is_none());
    for changed in changed_submissions(request) {
        assert!(read(&e, &observed, &launch, &changed).is_none());
    }
    // A later assessment is legitimate history, never part of this
    // original submission. A historical read requires no live child.
    let mut later = stored::published(&e);
    retained::assess(&mut e, &later, |_| {});
    let d = later.transaction().unwrap();
    assert!(read(&e, &observed, &launch, &bytes).is_none());
    assert_eq!(
        retained::read(&e, &h, &d, &mut Budget::new())
            .unwrap()
            .response,
        original.response
    );
}

#[test]
fn the_stored_submission_checks_both_snapshots_with_one_budget() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let mut published = stored::published(&e);
    let h = prior.transaction().unwrap();
    let c = published.transaction().unwrap();
    let observed = original();
    let launch = "d".repeat(64);
    let session = canonical(&current_session()).unwrap();
    let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let read = |after: &Transaction<'_>, budget: &mut Budget| {
        let child = Submission {
            source: ReportSource::fixture(&observed, &launch, &session),
            request: &request,
        };
        e.with_publication(|p, local| p.verify_stored_submission(&h, after, local, child, budget))
    };
    let changes = (h.total_changes(), c.total_changes());
    let mut standalone = Budget::new();
    let stored = stored::check(&e, &h, &c, &mut standalone).unwrap();
    // Include both read_uncommitted results in the same budget.
    let extra = 2 + 64 + canonical(&observed.member).unwrap().len() + session.len() + request.len();
    let mut exact = Budget::new();
    exact.charge(standalone.remaining_bytes() - extra).unwrap();
    for _ in 0..5 {
        standalone.observe().unwrap();
    }
    while standalone.observe().is_some() {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(read(&c, &mut short).is_none());
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(read(&c, &mut short).is_none());
    assert_eq!(read(&c, &mut exact).unwrap().response, stored.response);
    assert_eq!(exact.remaining_bytes(), 0);
    assert!(exact.observe().is_none());
    assert_eq!((h.total_changes(), c.total_changes()), changes);
    assert!(read(&h, &mut Budget::new()).is_none());
    c.commit().unwrap();
    assert_eq!(
        published
            .execute("DELETE FROM main.report_receipts", [])
            .unwrap(),
        1
    );
    let c = published.transaction().unwrap();
    assert!(submit(&e, &h, &observed, &launch, &request, &mut Budget::new()).is_some());
    assert!(read(&c, &mut Budget::new()).is_none());
}
