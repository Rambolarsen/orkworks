use super::*;

#[test]
fn a_bare_assignment_cannot_prepare_the_trial() {
    let f = Fixture::fresh();
    let mut trial = f.after(6);
    assert_eq!(
        trial.run.state.launch,
        Launch::Allocated(f.child.assignment.allocation)
    );
    assert_eq!(
        deny_step(&mut trial, f.launch()[6], None),
        Refusal::Unauthorized
    );
    assert!(trial.run.state.occupied());
}

impl Fixture {
    fn begin(&self, trial: &mut Trial) -> Worker {
        trial
            .begin_preparation(&self.binding, self.launch()[6].evidence, self.expected())
            .unwrap()
    }

    fn handoff(&self, trial: &mut Trial) -> Handoff {
        self.begin(trial)
            .publish(Saved::new(self.original()).view(), published())
            .unwrap()
    }

    fn cancel_preparation(&self, trial: &mut Trial) {
        let review = Review {
            context: id(55),
            expected_run: trial.run.state.versions.run,
            input: self.binding.plan.input,
            target: Target::Cancel(id(56)),
        };
        assert_eq!(
            trial.apply(self.main(review), None).unwrap().phase,
            Phase::Cancelled
        );
    }

    fn assert_fenced(&self, trial: &mut Trial) {
        let before = trial.run.state.clone();
        let events = self.launch();
        assert!(trial
            .begin_preparation(&self.binding, events[6].evidence, self.expected())
            .is_err());
        deny_step(trial, events[6], None);
        deny_step(trial, events[7], Some(self.open()));
        deny_read(trial, self.admission(&self.open()));
        assert_eq!(trial.run.state, before);
        assert!(trial.run.state.occupied());
    }
}

#[test]
fn only_the_original_handoff_advances_once_and_running_still_gates_the_read() {
    let f = Fixture::fresh();
    let grant = f.launch()[6].evidence;
    let mut trial = f.after(6);
    let before = trial.run.state.clone();
    let handoff = f.handoff(&mut trial);
    assert_eq!(trial.run.state, before);
    let mut identical = f.after(6);
    let other = f.handoff(&mut identical);
    assert!(trial.prepare(&f.binding, grant, other).is_err());
    assert_eq!(trial.run.state, before);
    let decision = trial.prepare(&f.binding, grant, handoff).unwrap();
    assert_eq!(
        decision.versions,
        Versions {
            run: 8,
            plan: Some(2),
            task: Some(5)
        }
    );
    assert_eq!(trial.run.state.launch, Launch::Prepared(f.child.assignment));
    assert!(trial.run.state.occupied());
    assert!(trial
        .begin_preparation(&f.binding, grant, f.expected())
        .is_err());
    deny_step(&mut trial, f.launch()[6], None);
    deny_read(&mut trial, f.admission(&f.open()));
    f.apply_launch(&mut trial, f.launch()[7]);
    deny_read(&mut trial, f.admission(&f.open()));
    f.apply_launch(&mut trial, f.launch()[8]);
    assert!(trial.read(f.admission(&f.open())).unwrap() == f.line[..32]);
}

#[test]
fn current_approval_and_allocation_must_match_before_the_permit() {
    let f = Fixture::fresh();
    let grant = f.launch()[6].evidence;
    let mut unapproved = f.after(2);
    assert!(unapproved
        .begin_preparation(&f.binding, grant, f.expected())
        .is_err());
    assert!(!unapproved.run.state.occupied());
    let changes: &[fn(&mut Expected)] = &[
        |e| e.source.scope.binding.parent.generation = id(77),
        |e| e.source.scope.parent_attachment = id(77),
        |e| e.source.scope.digest = id(77),
        |e| e.source.scope.startup = id(77),
        |e| e.source.scope.group = id(77),
        |e| e.source.scope.report.revision = id(77),
        |e| e.source.review.context = id(77),
        |e| e.source.versions.task = Some(2),
        |e| e.source.assignment.attempt.frozen_task = 4,
        |e| e.source.assignment.allocation = id(77),
        |e| e.capture.permit.sequence = 0,
        |e| e.capture.permit.sidecar = id(77),
        |e| e.capture.before.generation = i64::MAX,
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut trial = f.after(6);
        let before = trial.run.state.clone();
        let mut request = f.expected();
        change(&mut request);
        assert!(
            trial.begin_preparation(&f.binding, grant, request).is_err(),
            "case {index}"
        );
        assert_eq!(trial.run.state, before);
    }
}

#[test]
fn closure_in_either_order_never_restores_the_grant_or_releases_the_slot() {
    let f = Fixture::fresh();
    let mut revoked = f.after(6);
    f.cancel_preparation(&mut revoked);
    f.assert_fenced(&mut revoked);

    let grant = f.launch()[6].evidence;
    let mut late = f.after(6);
    let packet = f.packet();
    let worker = late
        .begin_preparation(&f.binding, grant, packet.request(&f))
        .unwrap();
    f.cancel_preparation(&mut late);
    let cancelled = late.run.state.clone();
    let committed = packet.saved(&f);
    let reply = worker
        .publish(committed.view(), packet.published())
        .unwrap();
    assert!(late.prepare(&f.binding, grant, reply).is_err());
    assert_eq!(
        packet.request(&f).resolve(
            f.reader(committed.current),
            committed.view(),
            Some(packet.proof(committed.current))
        ),
        Disposition::Prepared(packet.at())
    );
    f.assert_fenced(&mut late);
    assert_eq!(late.run.state, cancelled);
}

#[test]
fn a_lost_reply_cannot_be_replayed_even_after_authorized_lookup() {
    let f = Fixture::fresh();
    let mut trial = f.after(6);
    let packet = f.packet();
    let mut evidence = packet.saved(&f);
    let worker = trial
        .begin_preparation(&f.binding, f.launch()[6].evidence, packet.request(&f))
        .unwrap();
    let reply = worker.publish(evidence.view(), packet.published()).unwrap();
    let interrupt = f.event(
        Evidence::Owner,
        Action::Interrupted(f.child.assignment.attempt),
    );
    assert_eq!(trial.apply(interrupt, None).unwrap().phase, Phase::Blocked);
    let before = trial.run.state.clone();
    evidence.later();
    for _ in 0..2 {
        assert_eq!(
            packet.request(&f).resolve(
                f.reader(evidence.current),
                evidence.view(),
                Some(packet.proof(evidence.current))
            ),
            Disposition::Prepared(packet.at())
        );
    }
    assert!(trial
        .prepare(&f.binding, f.launch()[6].evidence, reply)
        .is_err());
    f.assert_fenced(&mut trial);
    assert_eq!(trial.run.state, before);
    f.cancel_preparation(&mut trial);
}

#[test]
fn a_consumed_permit_cannot_be_retried_on_uncertainty_rollback_or_drift() {
    let f = Fixture::fresh();
    let source = f.original();
    let committed = Saved::new(f.original());
    let mut later = Saved::new(f.original());
    later.later();
    let view = committed.view();
    let mut changed = capture();
    changed.reads = id(77);
    for (observation, publication) in [
        (
            Observation {
                owner: OwnerOutcome::Unknown,
                ..view
            },
            published(),
        ),
        (
            Observation {
                owner: OwnerOutcome::RolledBack {
                    source: &source,
                    capture: capture(),
                    restored_reads: id(35),
                },
                current: before(),
                ordinary: &[],
                hierarchy: &[],
            },
            published(),
        ),
        (
            Observation {
                owner: OwnerOutcome::Committed {
                    capture: changed,
                    at: saved(),
                },
                ..view
            },
            published(),
        ),
        (
            Observation {
                hierarchy: &[],
                ..view
            },
            published(),
        ),
        (later.view(), published()),
        (
            view,
            Publication {
                at: before(),
                ..published()
            },
        ),
        (
            view,
            Publication {
                ordinary: id(91),
                ..published()
            },
        ),
        (
            view,
            Publication {
                hierarchy: id(91),
                ..published()
            },
        ),
    ] {
        let mut trial = f.after(6);
        let before = trial.run.state.clone();
        let worker = f.begin(&mut trial);
        assert!(worker.publish(observation, publication).is_err());
        f.assert_fenced(&mut trial);
        assert_eq!(trial.run.state, before);
        f.cancel_preparation(&mut trial);
    }
}

#[test]
fn lost_owner_or_stale_grant_cannot_install_a_staged_decision() {
    let f = Fixture::fresh();
    let grant = f.launch()[6].evidence;
    for action in [Action::ParentLost(f.binding.parent), Action::WorkspaceLost] {
        let mut trial = f.after(6);
        let reply = f.handoff(&mut trial);
        trial.apply(f.event(Evidence::Owner, action), None).unwrap();
        let before = trial.run.state.clone();
        assert!(trial.prepare(&f.binding, grant, reply).is_err());
        f.assert_fenced(&mut trial);
        assert_eq!(trial.run.state, before);
    }
    let changed = Binding {
        lease: id(80),
        ..f.binding
    };
    let stale = Evidence::Grant {
        approved: &f.binding,
        approval: id(99),
    };
    for (current, evidence) in [(&changed, grant), (&f.binding, stale)] {
        let mut trial = f.after(6);
        let before = trial.run.state.clone();
        let reply = f.handoff(&mut trial);
        assert!(trial.prepare(current, evidence, reply).is_err());
        f.assert_fenced(&mut trial);
        assert_eq!(trial.run.state, before);
    }
}

#[test]
fn dropping_either_end_of_the_live_exchange_never_reopens_preparation() {
    let f = Fixture::fresh();
    let wrong = Evidence::Grant {
        approved: &f.binding,
        approval: id(81),
    };
    let mut trial = f.after(6);
    let before = trial.run.state.clone();
    assert!(trial
        .begin_preparation(&f.binding, wrong, f.expected())
        .is_err());
    drop(f.begin(&mut trial));
    f.assert_fenced(&mut trial);
    assert_eq!(trial.run.state, before);

    let mut no_reply = f.after(6);
    drop(f.handoff(&mut no_reply));
    f.assert_fenced(&mut no_reply);
    f.cancel_preparation(&mut no_reply);
}

#[test]
fn only_the_owner_can_interrupt_the_original_prepared_child_before_spawn() {
    let f = Fixture::fresh();
    let mut trial = f.after(7);
    let attempt = f.child.assignment.attempt;
    let interrupt = Action::Interrupted(attempt);
    deny_step(&mut trial, f.event(f.launch()[6].evidence, interrupt), None);
    let other = Attempt {
        child_session: id(74),
        ..attempt
    };
    deny_step(
        &mut trial,
        f.event(Evidence::Owner, Action::Interrupted(other)),
        None,
    );
    trial
        .apply(f.event(Evidence::Owner, interrupt), None)
        .unwrap();
    assert_eq!(trial.run.state.phase, Phase::Blocked);
    assert_eq!(trial.run.state.launch, Launch::Prepared(f.child.assignment));
    f.assert_fenced(&mut trial);
}

#[test]
fn exhausted_versions_do_not_stage_a_partial_preparation() {
    let f = Fixture::fresh();
    let mut trial = f.after(6);
    trial.run.state.versions.task = Some(COUNTER_MAX);
    let before = trial.run.state.clone();
    let mut expected = f.expected();
    expected.source.versions = before.versions;
    assert!(matches!(
        trial.begin_preparation(&f.binding, f.launch()[6].evidence, expected),
        Err(Refusal::Exhausted)
    ));
    assert_eq!(trial.run.state, before);
    assert!(matches!(trial.source, Source::Unprepared { .. }));
}
