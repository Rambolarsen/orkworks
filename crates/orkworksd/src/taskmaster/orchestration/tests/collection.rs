use super::*;
use events::{Hint, Notice, Reply, Snapshot, Ticket};

#[test]
fn knowing_the_answer_cannot_replace_the_original_parents_read() {
    let mut run = after(11);
    let before = run.state.clone();
    let answer = run.apply(parent(Action::Coordinate(RESULT)));
    assert_eq!(answer, Err(Refusal::Unauthorized));
    assert_eq!(run.state, before);
    assert!(run.state.result.is_none() && run.state.occupied());
}

fn wait(run: &mut ResearchRun, from: &Snapshot, now: u64, seconds: u8) -> Result<Reply, Refusal> {
    run.parent_events(&BINDING, PARENT)
        .wait(from.cursor(), Duration::from_secs(now), seconds)
}

fn pending(reply: Reply) -> Ticket {
    let Reply::Pending(ticket) = reply else {
        panic!("expected a pending wait")
    };
    ticket
}

fn poll(run: &mut ResearchRun, ticket: Ticket, now: u64) -> Reply {
    run.parent_events(&BINDING, PARENT)
        .poll(ticket, Duration::from_secs(now))
        .unwrap()
}

#[test]
fn proposals_results_and_summaries_share_one_parent_window_separate_from_waits() {
    let mut run = after(12);
    let installed = run.state.result.unwrap().decision;
    // One proposal, one result and eight exact receipt lookups.
    for _ in 0..8 {
        replay(&mut run, parent(Action::Coordinate(RESULT)), installed);
    }
    let summary = sequence()[12];
    assert_eq!(refused(&mut run, summary), Refusal::RateLimited);
    let current = read_parent(&mut run);
    assert!(matches!(
        wait(&mut run, &current, 0, 0),
        Ok(Reply::NoChange)
    ));
    let fresh = Event {
        evidence: Evidence::Parent(PARENT, Duration::from_secs(60)),
        ..summary
    };
    run.apply(fresh).unwrap();
    assert!(run.state.summary.is_some());
}

#[test]
fn hints_cannot_replace_a_current_read_even_when_task_version_is_unchanged() {
    let mut run = after(9);
    run.apply(sequence()[10]).unwrap();
    let early = read_parent(&mut run);
    assert!(early.ready() && early.report().is_none());
    let ticket = pending(wait(&mut run, &early, 0, 30).unwrap());
    let publish = event(
        Evidence::Child(CHILD, Duration::ZERO),
        Action::Publish(Report {
            expected_task: 8,
            ..REPORT
        }),
    );
    let receipt = run.apply(publish).unwrap();
    replay(&mut run, publish, receipt);
    let Reply::Changed(hints) = poll(&mut run, ticket, 1) else {
        panic!("expected report")
    };
    assert_eq!(
        hints,
        [Hint {
            cursor: 11,
            run: 12,
            notice: Notice::Report(REPORT.head)
        }]
    );
    assert_eq!(early.task_version(), Some(RESULT.expected_task));
    assert_eq!(refused(&mut run, collected(&early, RESULT)), Refusal::Stale);
    assert_eq!(
        refused(
            &mut run,
            collected(
                &early,
                Coordination {
                    outcome: Outcome::Blocked,
                    ..RESULT
                }
            )
        ),
        Refusal::Stale
    );

    let read = read_parent(&mut run);
    assert_eq!(read.report().unwrap().head, REPORT.head);
    let result = run.apply(collected(&read, RESULT)).unwrap();
    run.apply(sequence()[12]).unwrap();
    replay(&mut run, collected(&read, RESULT), result);
    replay(&mut run, sequence()[11], result);
    let latest = read_parent(&mut run);
    assert_eq!(latest.summary(), Some(id(27)));
    assert_eq!(latest.result(), Some(&RESULT));
    assert_eq!(
        refused(
            &mut run,
            collected(
                &read,
                Coordination {
                    request: id(99),
                    ..RESULT
                }
            )
        ),
        Refusal::Conflict
    );
    let Reply::Changed(hints) = wait(&mut run, &read, 2, 0).unwrap() else {
        panic!("expected result and summary")
    };
    assert_eq!(
        hints.iter().map(|e| e.notice).collect::<Vec<_>>(),
        [Notice::Result(BINDING.plan.task), Notice::Summary(id(27))]
    );
}

#[test]
fn reads_cursors_and_outstanding_waits_belong_to_one_live_owner() {
    let mut run = after(11);
    let mut peer = after(11);
    let foreign = read_parent(&mut peer);
    let read = read_parent(&mut run);
    assert_eq!(
        refused(&mut run, collected(&foreign, RESULT)),
        Refusal::Unauthorized
    );
    assert_eq!(
        wait(&mut run, &foreign, 0, 0).unwrap_err(),
        Refusal::Unauthorized
    );
    let ticket = pending(wait(&mut peer, &foreign, 0, 30).unwrap());
    let own = pending(wait(&mut run, &read, 0, 30).unwrap());
    assert_eq!(
        run.parent_events(&BINDING, PARENT)
            .poll(ticket, Duration::ZERO)
            .unwrap_err(),
        Refusal::Unauthorized
    );
    for parent in [
        OTHER,
        Runtime {
            session: id(99),
            ..PARENT
        },
    ] {
        assert_eq!(
            run.parent_events(&BINDING, parent).snapshot().unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            run.parent_events(&BINDING, parent)
                .wait(read.cursor(), Duration::ZERO, 0)
                .unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            refused(
                &mut run,
                event(
                    Evidence::Collected(parent, Duration::ZERO, &read),
                    Action::Coordinate(RESULT)
                )
            ),
            Refusal::Unauthorized
        );
    }
    for current in [
        Binding {
            lease: id(99),
            ..BINDING
        },
        Binding {
            workspace: id(99),
            ..BINDING
        },
        Binding {
            sidecar: id(99),
            ..BINDING
        },
        Binding {
            parent: OTHER,
            ..BINDING
        },
    ] {
        assert_eq!(
            run.parent_events(&current, PARENT).snapshot().unwrap_err(),
            Refusal::Stale
        );
        assert_eq!(
            run.parent_events(&current, PARENT)
                .wait(read.cursor(), Duration::ZERO, 0)
                .unwrap_err(),
            Refusal::Stale
        );
        assert_eq!(
            refused(
                &mut run,
                Event {
                    current: &current,
                    ..collected(&read, RESULT)
                }
            ),
            Refusal::Stale
        );
    }
    run.apply(collected(&read, RESULT)).unwrap();
    assert!(matches!(poll(&mut run, own, 1), Reply::Changed(_)));
    assert_eq!(
        refused(&mut run, collected(&foreign, RESULT)),
        Refusal::Unauthorized
    );
}

#[test]
fn one_wait_expires_or_drops_without_losing_a_later_event() {
    let mut run = after(9);
    let read = read_parent(&mut run);
    assert_eq!(wait(&mut run, &read, 0, 31).unwrap_err(), Refusal::Stale);
    assert!(matches!(wait(&mut run, &read, 0, 0), Ok(Reply::NoChange)));
    let ticket = pending(wait(&mut run, &read, 0, 30).unwrap());
    assert_eq!(wait(&mut run, &read, 1, 1).unwrap_err(), Refusal::Capacity);
    let ticket = pending(poll(&mut run, ticket, 29));
    assert_eq!(wait(&mut run, &read, 2, 0).unwrap_err(), Refusal::Stale);
    assert!(matches!(poll(&mut run, ticket, 30), Reply::NoChange));

    drop(pending(wait(&mut run, &read, 30, 1).unwrap()));
    let expired = pending(wait(&mut run, &read, 30, 1).unwrap());
    let current = pending(wait(&mut run, &read, 31, 1).unwrap());
    assert_eq!(
        run.parent_events(&BINDING, PARENT)
            .poll(expired, Duration::from_secs(31))
            .unwrap_err(),
        Refusal::Unauthorized
    );
    assert!(matches!(poll(&mut run, current, 32), Reply::NoChange));

    run.apply(sequence()[9]).unwrap();
    let Reply::Changed(hints) = wait(&mut run, &read, 33, 0).unwrap() else {
        panic!("expected report")
    };
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].notice, Notice::Report(REPORT.head));
    let latest = read_parent(&mut run);
    assert_eq!(
        run.parent_events(&BINDING, PARENT)
            .wait(latest.cursor(), Duration::MAX, 1)
            .unwrap_err(),
        Refusal::Exhausted
    );
}

#[test]
fn sixty_wait_requests_expire_individually_without_blocking_reads_or_control() {
    let mut run = after(9);
    let read = read_parent(&mut run);
    let before = run.state.clone();
    for _ in 0..61 {
        assert_eq!(
            run.parent_events(&BINDING, OTHER)
                .wait(read.cursor(), Duration::ZERO, 1)
                .unwrap_err(),
            Refusal::Unauthorized
        );
    }
    let ticket = pending(wait(&mut run, &read, 0, 30).unwrap());
    assert_eq!(wait(&mut run, &read, 1, 2).unwrap_err(), Refusal::Capacity);
    drop(ticket);
    for _ in 2..60 {
        assert!(matches!(wait(&mut run, &read, 2, 0), Ok(Reply::NoChange)));
    }
    assert_eq!(
        wait(&mut run, &read, 59, 0).unwrap_err(),
        Refusal::RateLimited
    );
    assert!(matches!(wait(&mut run, &read, 60, 0), Ok(Reply::NoChange)));
    assert_eq!(
        wait(&mut run, &read, 60, 0).unwrap_err(),
        Refusal::RateLimited
    );
    let ticket = pending(wait(&mut run, &read, 61, 2).unwrap());
    assert_eq!(
        wait(&mut run, &read, 61, 0).unwrap_err(),
        Refusal::RateLimited
    );
    assert_eq!(run.state, before);
    run.apply(sequence()[9]).unwrap();
    assert!(matches!(poll(&mut run, ticket, 61), Reply::Changed(_)));
    assert_eq!(read_parent(&mut run).report(), Some(&REPORT));
    assert_eq!(run.report_requests.admitted.len(), 1);
    run.apply(cancel(&run)).unwrap();
    assert!(run.state.closed() && run.state.occupied());
}

#[test]
fn pending_waits_recheck_authority_before_disclosing_any_changes() {
    let mut unattached = after(0);
    assert_eq!(
        unattached
            .parent_events(&BINDING, PARENT)
            .snapshot()
            .unwrap_err(),
        Refusal::Unauthorized
    );
    for loss in [
        owner(Action::ParentLost(PARENT)),
        owner(Action::WorkspaceLost),
    ] {
        let mut run = after(9);
        let start = read_parent(&mut run);
        let ticket = pending(wait(&mut run, &start, 0, 30).unwrap());
        run.apply(sequence()[9]).unwrap();
        run.apply(sequence()[10]).unwrap();
        let latest = read_parent(&mut run);
        run.apply(loss).unwrap();
        assert!(matches!(poll(&mut run, ticket, 1), Reply::Revoked));
        assert_eq!(
            run.parent_events(&BINDING, PARENT).snapshot().unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            wait(&mut run, &start, 2, 0).unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            refused(&mut run, collected(&latest, RESULT)),
            Refusal::Unauthorized
        );
        assert!(run.state.occupied() && run.state.result.is_none());
    }
    for (current, parent) in [
        (
            Binding {
                lease: id(99),
                ..BINDING
            },
            PARENT,
        ),
        (BINDING, OTHER),
    ] {
        let mut run = after(9);
        let start = read_parent(&mut run);
        let ticket = pending(wait(&mut run, &start, 0, 30).unwrap());
        run.apply(sequence()[9]).unwrap();
        assert!(matches!(
            run.parent_events(&current, parent)
                .poll(ticket, Duration::ZERO),
            Ok(Reply::Revoked)
        ));
    }
    for finish in [false, true] {
        let mut run = after(11);
        let read = read_parent(&mut run);
        let ticket = pending(wait(&mut run, &read, 0, 30).unwrap());
        run.apply(collected(&read, RESULT)).unwrap();
        run.apply(sequence()[12]).unwrap();
        let closure = if finish { sequence()[13] } else { cancel(&run) };
        run.apply(closure).unwrap();
        assert!(matches!(poll(&mut run, ticket, 1), Reply::RunClosed));
        assert_eq!(
            run.parent_events(&BINDING, PARENT).snapshot().unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            wait(&mut run, &read, 1, 0).unwrap_err(),
            Refusal::Unauthorized
        );
        assert_eq!(
            refused(&mut run, collected(&read, RESULT)),
            Refusal::Unauthorized
        );
        assert!(run.state.occupied());
    }
}

#[test]
fn pending_revocation_survives_later_cancellation() {
    let mut run = after(9);
    let read = read_parent(&mut run);
    let ticket = pending(wait(&mut run, &read, 0, 30).unwrap());
    run.apply(owner(Action::ParentLost(PARENT))).unwrap();
    run.apply(cancel(&run)).unwrap();
    assert!(matches!(poll(&mut run, ticket, 1), Reply::Revoked));
}

#[test]
fn approval_blocker_and_capacity_hints_reference_committed_records() {
    let mut run = after(1);
    let initial = read_parent(&mut run);
    for step in &sequence()[1..9] {
        run.apply(*step).unwrap();
    }
    let Reply::Changed(hints) = wait(&mut run, &initial, 0, 0).unwrap() else {
        panic!("expected startup events")
    };
    let plan = BINDING.plan;
    assert_eq!(hints.len(), 8);
    assert_eq!(hints[0].notice, Notice::Proposal(plan.definition));
    assert_eq!(hints[1].notice, Notice::Approval(plan.definition));
    assert!(hints[2..]
        .iter()
        .all(|hint| hint.notice == Notice::Launch(plan.task)));
    for (i, hint) in hints.iter().enumerate() {
        assert_eq!((hint.cursor, hint.run), (2 + i as u32, 3 + i as u32));
    }

    let running = read_parent(&mut run);
    run.apply(sequence()[10]).unwrap();
    let ready = read_parent(&mut run);
    let blocked = Coordination {
        outcome: Outcome::Blocked,
        ..RESULT
    };
    let receipt = run.apply(collected(&ready, blocked)).unwrap();
    let read = read_parent(&mut run);
    assert_eq!(read.decision(), receipt);
    assert_eq!(read.result(), Some(&blocked));
    assert!(read.occupied());
    run.apply(owner(Action::Ended(CHILD))).unwrap();
    let Reply::Changed(hints) = wait(&mut run, &running, 1, 0).unwrap() else {
        panic!("expected task events")
    };
    assert_eq!(
        hints.iter().map(|h| h.notice).collect::<Vec<_>>(),
        [
            Notice::Ready(plan.task),
            Notice::Blocker(plan.task),
            Notice::CapacityReleased(plan.task)
        ]
    );
    let latest = read_parent(&mut run);
    assert!(!latest.occupied());
    assert_eq!(latest.decision().phase, Phase::Blocked);
    assert_eq!(latest.result(), Some(&blocked));
    assert!(latest.summary().is_none());
}
