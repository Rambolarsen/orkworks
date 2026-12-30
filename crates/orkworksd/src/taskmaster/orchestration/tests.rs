use super::*;

mod collection;
#[path = "tests/ordinary.rs"]
mod ordinary_tests;
mod report_requests;

const fn id(byte: u8) -> Id {
    Id([byte; 32])
}

const PARENT: Runtime = Runtime {
    session: id(1),
    generation: id(2),
};
const BINDING: Binding = Binding {
    run: id(3),
    workspace: id(4),
    lease: id(5),
    sidecar: id(6),
    repository: id(7),
    source_tree: id(8),
    parent: PARENT,
    initial_input: id(9),
    plan: Plan {
        definition: id(10),
        revision: 1,
        input: id(11),
        configuration: id(12),
        task: id(13),
        destination: id(14),
    },
};
const APPROVAL: Review = Review {
    context: id(15),
    expected_run: 3,
    input: BINDING.plan.input,
    target: Target::Approve(id(16)),
};
const GRANT: Evidence<'static> = Evidence::Grant {
    approved: &BINDING,
    approval: id(16),
};
const ATTEMPT: Attempt = Attempt {
    reservation: id(17),
    child_session: id(19),
    frozen_task: 2,
};
const ASSIGNMENT: Assignment = Assignment {
    attempt: ATTEMPT,
    allocation: id(18),
    attachment: id(28),
};
const CHILD: Child = Child {
    assignment: ASSIGNMENT,
    generation: id(20),
};
const REPORT: Report = Report {
    child: CHILD,
    expected_task: 7,
    request: id(21),
    head: id(22),
    value: id(23),
    input: id(24),
};
const RESULT: Coordination = Coordination {
    child: CHILD,
    expected_task: 8,
    request: id(25),
    outcome: Outcome::Completed {
        head: REPORT.head,
        value: REPORT.value,
    },
};
const FINISH: Review = Review {
    context: id(26),
    expected_run: 14,
    input: REPORT.input,
    target: Target::FinishResearch(id(27)),
};

fn event(evidence: Evidence<'_>, action: Action) -> Event<'_> {
    Event {
        current: &BINDING,
        startup: matches!(action, Action::Publish(_)).then_some(ordinary::Startup::SimulatedReport),
        evidence,
        action,
    }
}

fn launch(step: Step) -> Event<'static> {
    let mut launch = event(GRANT, Action::Launch(ATTEMPT, step));
    if matches!(step, Step::Spawn(_) | Step::Running(_)) {
        launch.startup = Some(ordinary::Startup::Simulated(step));
    }
    launch
}

fn ui(review: Review) -> Event<'static> {
    event(Evidence::Main(&BINDING, review), Action::Ui(review))
}

fn sequence() -> [Event<'static>; 14] {
    let parent = Evidence::Parent(PARENT, Duration::ZERO);
    [
        event(Evidence::Owner, Action::AttachParent(PARENT)),
        event(parent, Action::Propose { expected_run: 2 }),
        ui(APPROVAL),
        event(
            GRANT,
            Action::Reserve {
                expected_run: 4,
                reservation: ATTEMPT.reservation,
                child_session: ATTEMPT.child_session,
                occupied: 0,
            },
        ),
        event(GRANT, Action::Launch(ATTEMPT, Step::Allocate)),
        event(
            GRANT,
            Action::Launch(ATTEMPT, Step::Allocated(ASSIGNMENT.allocation)),
        ),
        event(GRANT, Action::Launch(ATTEMPT, Step::Prepare(ASSIGNMENT))),
        launch(Step::Spawn(CHILD)),
        launch(Step::Running(CHILD)),
        event(
            Evidence::Child(CHILD, Duration::ZERO),
            Action::Publish(REPORT),
        ),
        event(Evidence::CodexStop(CHILD), Action::Ready),
        event(parent, Action::Coordinate(RESULT)),
        event(
            parent,
            Action::Synthesize {
                expected_run: 13,
                input: REPORT.input,
                head: REPORT.head,
                summary: id(27),
            },
        ),
        ui(FINISH),
    ]
}

#[test]
fn one_original_child_from_parent_attachment_to_research_only_finish() {
    let mut run = ResearchRun::new(BINDING).unwrap();
    assert_eq!(
        run.state.versions,
        Versions {
            run: 1,
            plan: None,
            task: None
        }
    );
    let expected = [
        (Phase::Assessing, None, None),
        (Phase::AwaitingApproval, Some(1), Some(1)),
        (Phase::Researching, Some(2), Some(1)),
        (Phase::Researching, Some(2), Some(2)),
        (Phase::Researching, Some(2), Some(3)),
        (Phase::Researching, Some(2), Some(4)),
        (Phase::Researching, Some(2), Some(5)),
        (Phase::Researching, Some(2), Some(6)),
        (Phase::Researching, Some(2), Some(7)),
        (Phase::Researching, Some(2), Some(7)),
        (Phase::Researching, Some(2), Some(8)),
        (Phase::Synthesizing, Some(3), Some(9)),
        (Phase::Synthesizing, Some(3), Some(9)),
        (Phase::Complete, Some(3), Some(9)),
    ];
    for (i, (event, (phase, plan, task))) in sequence().into_iter().zip(expected).enumerate() {
        let decision = apply_step(&mut run, event).unwrap();
        assert_eq!(
            decision.versions,
            Versions {
                run: i as u32 + 2,
                plan,
                task
            }
        );
        assert_eq!(decision.versions, run.state.versions);
        assert_eq!(phase, run.state.phase);
        assert_eq!(run.state.occupied(), i >= 3);
        assert_eq!(run.state.attempt, (i >= 3).then_some(ATTEMPT));
        assert_eq!(run.state.grant_eligible(), (2..11).contains(&i));
    }
    assert_eq!(run.state.launch, Launch::Running(CHILD));
    assert_eq!(
        run.state.readiness.unwrap().request,
        Readiness::CodexStop(CHILD)
    );
    assert_eq!(run.state.result.unwrap().request, RESULT);
    assert_eq!(run.state.summary.unwrap().request, id(27));
}

pub(super) fn after(steps: usize) -> ResearchRun {
    let mut run = ResearchRun::new(BINDING).unwrap();
    for step in sequence().into_iter().take(steps) {
        apply_step(&mut run, step).unwrap();
    }
    run
}

fn read_parent(run: &mut ResearchRun) -> events::Snapshot {
    run.parent_events(&BINDING, PARENT).snapshot().unwrap()
}

fn collected(read: &events::Snapshot, result: Coordination) -> Event<'_> {
    event(
        Evidence::Collected(PARENT, Duration::ZERO, read),
        Action::Coordinate(result),
    )
}

// Only the successful fixture sequence collects automatically. Refusal and
// replay cases control exactly which observation, if any, accompanies a call.
fn apply_step(run: &mut ResearchRun, step: Event<'_>) -> Result<Decision, Refusal> {
    if let (Evidence::Parent(parent, now), Action::Coordinate(_)) = (step.evidence, step.action) {
        let read = run.parent_events(step.current, parent).snapshot()?;
        return run.apply(Event {
            evidence: Evidence::Collected(parent, now, &read),
            ..step
        });
    }
    run.apply(step)
}

fn refuse_result(run: &mut ResearchRun, result: Coordination) -> Refusal {
    let read = read_parent(run);
    refused(run, collected(&read, result))
}

fn refused(run: &mut ResearchRun, event: Event<'_>) -> Refusal {
    let before = run.state.clone();
    let refusal = run.apply(event).unwrap_err();
    assert_eq!(run.state, before, "refusal mutated the run");
    refusal
}

fn replay(run: &mut ResearchRun, event: Event<'_>, original: Decision) {
    let before = run.state.clone();
    assert_eq!(run.apply(event), Ok(original));
    assert_eq!(run.state, before);
}

fn parent(action: Action) -> Event<'static> {
    event(Evidence::Parent(PARENT, Duration::ZERO), action)
}

const OTHER: Runtime = Runtime {
    generation: id(99),
    ..PARENT
};
const OTHER_CHILD: Child = Child {
    generation: id(99),
    ..CHILD
};

#[test]
fn proposal_and_ui_do_not_confer_launch_rights() {
    let mut run = after(2);
    let [_, _, approve, reserve, ..] = sequence();
    refused(&mut run, reserve);
    refused(&mut run, parent(approve.action));
    refused(
        &mut run,
        ui(Review {
            expected_run: 2,
            ..APPROVAL
        }),
    );
    refused(
        &mut run,
        ui(Review {
            input: BINDING.initial_input,
            ..APPROVAL
        }),
    );
    let unshown = Review {
        context: id(99),
        ..APPROVAL
    };
    refused(
        &mut run,
        event(Evidence::Main(&BINDING, APPROVAL), Action::Ui(unshown)),
    );
    assert!(!run.state.occupied());
    assert!(!run.state.grant_eligible());
    run.apply(approve).unwrap();
    refused(&mut run, parent(reserve.action));
    refused(
        &mut run,
        event(Evidence::Main(&BINDING, APPROVAL), reserve.action),
    );
    refused(
        &mut run,
        event(
            GRANT,
            Action::Reserve {
                expected_run: 3,
                reservation: id(17),
                child_session: ATTEMPT.child_session,
                occupied: 0,
            },
        ),
    );
    let full = event(
        GRANT,
        Action::Reserve {
            expected_run: 4,
            reservation: id(17),
            child_session: ATTEMPT.child_session,
            occupied: 1,
        },
    );
    assert_eq!(refused(&mut run, full), Refusal::Capacity);
    assert!(!run.state.occupied());
    run.apply(reserve).unwrap();
    refused(
        &mut run,
        event(
            GRANT,
            Action::Reserve {
                expected_run: 5,
                reservation: id(99),
                child_session: ATTEMPT.child_session,
                occupied: 0,
            },
        ),
    );
    assert!(run.state.occupied());
}

#[test]
fn every_step_rechecks_binding_and_authority_including_before_replay() {
    let plan = BINDING.plan;
    let changed = [
        Binding {
            run: id(99),
            ..BINDING
        },
        Binding {
            workspace: id(99),
            ..BINDING
        },
        Binding {
            lease: id(99),
            ..BINDING
        },
        Binding {
            sidecar: id(99),
            ..BINDING
        },
        Binding {
            repository: id(99),
            ..BINDING
        },
        Binding {
            source_tree: id(99),
            ..BINDING
        },
        Binding {
            parent: OTHER,
            ..BINDING
        },
        Binding {
            initial_input: id(99),
            ..BINDING
        },
        Binding {
            plan: Plan {
                definition: id(99),
                ..plan
            },
            ..BINDING
        },
        Binding {
            plan: Plan {
                revision: 2,
                ..plan
            },
            ..BINDING
        },
        Binding {
            plan: Plan {
                input: id(99),
                ..plan
            },
            ..BINDING
        },
        Binding {
            plan: Plan {
                configuration: id(99),
                ..plan
            },
            ..BINDING
        },
        Binding {
            plan: Plan {
                task: id(99),
                ..plan
            },
            ..BINDING
        },
        Binding {
            plan: Plan {
                destination: id(99),
                ..plan
            },
            ..BINDING
        },
    ];
    let mut run = after(0);
    for step in sequence() {
        for current in &changed {
            assert_eq!(refused(&mut run, Event { current, ..step }), Refusal::Stale);
        }
        refused(
            &mut run,
            Event {
                evidence: Evidence::Parent(OTHER, Duration::ZERO),
                ..step
            },
        );
        if matches!(step.evidence, Evidence::Grant { .. }) {
            for evidence in [
                Evidence::Grant {
                    approved: &Binding {
                        parent: OTHER,
                        ..BINDING
                    },
                    approval: id(16),
                },
                Evidence::Grant {
                    approved: &BINDING,
                    approval: id(99),
                },
                Evidence::Parent(PARENT, Duration::ZERO),
                Evidence::Owner,
            ] {
                refused(&mut run, Event { evidence, ..step });
            }
        }
        apply_step(&mut run, step).unwrap();
        refused(
            &mut run,
            Event {
                current: &changed[0],
                ..step
            },
        );
    }
}

#[test]
fn reserving_the_parent_as_child_cannot_consume_the_slot() {
    let mut run = after(3);
    let reserve_parent = Action::Reserve {
        expected_run: 4,
        reservation: ATTEMPT.reservation,
        child_session: PARENT.session,
        occupied: 0,
    };
    assert_eq!(
        refused(&mut run, event(GRANT, reserve_parent)),
        Refusal::Conflict
    );
    assert!(!run.state.occupied());
    run.apply(sequence()[3]).unwrap();
    assert_eq!(run.state.attempt, Some(ATTEMPT));
}

#[test]
fn preparation_must_use_the_original_reserved_session() {
    let mut run = after(6);
    let replacement = Assignment {
        attempt: Attempt {
            child_session: id(99),
            ..ATTEMPT
        },
        ..ASSIGNMENT
    };
    for attempt in [ATTEMPT, replacement.attempt] {
        refused(
            &mut run,
            event(GRANT, Action::Launch(attempt, Step::Prepare(replacement))),
        );
    }
    run.apply(sequence()[6]).unwrap();
}

#[test]
fn an_exact_grant_and_child_identity_cannot_attest_delivery_or_start() {
    for (index, step) in [(7, Step::Spawn(CHILD)), (8, Step::Running(CHILD))] {
        let mut run = after(index);
        let before = run.state.clone();
        assert_eq!(
            run.apply(event(GRANT, Action::Launch(ATTEMPT, step))),
            Err(Refusal::Unauthorized),
            "step {index}"
        );
        assert_eq!(run.state, before);
        assert!(run.state.occupied());
        refused(&mut run, sequence()[9]);
    }
}

#[test]
fn delivery_and_start_evidence_are_not_interchangeable() {
    let steps = sequence();
    for (target, source) in [(7, 8), (8, 7), (6, 7), (9, 8)] {
        let mut run = after(target);
        let mixed = Event {
            startup: steps[source].startup,
            ..steps[target]
        };
        assert_eq!(refused(&mut run, mixed), Refusal::Unauthorized);
        run.apply(steps[target]).unwrap();
    }
}

#[test]
fn only_the_proposed_generation_can_confirm_a_pending_spawn() {
    for (proposed, other) in [(CHILD, OTHER_CHILD), (OTHER_CHILD, CHILD)] {
        let mut run = after(7);
        run.apply(launch(Step::Spawn(proposed))).unwrap();
        assert_eq!(run.state.launch, Launch::Spawning(proposed));
        assert_eq!(run.state.launch.attached_child(), None);
        refused(&mut run, launch(Step::Running(other)));
        refused(&mut run, owner(Action::Ended(proposed)));
        refused(
            &mut run,
            event(Evidence::CodexStop(proposed), Action::Ready),
        );
        let report = Report {
            child: proposed,
            expected_task: run.state.versions.task.unwrap(),
            ..REPORT
        };
        assert_eq!(
            refused(
                &mut run,
                event(
                    Evidence::Child(proposed, Duration::ZERO),
                    Action::Publish(report)
                )
            ),
            Refusal::Unauthorized
        );
        run.apply(launch(Step::Running(proposed))).unwrap();
        assert_eq!(run.state.launch.attached_child(), Some(proposed));
    }
}

#[test]
fn the_original_attachment_is_required_at_both_spawn_boundaries() {
    let mut run = after(7);
    let other = Child {
        assignment: Assignment {
            attachment: id(99),
            ..ASSIGNMENT
        },
        ..CHILD
    };
    refused(&mut run, launch(Step::Spawn(other)));
    run.apply(sequence()[7]).unwrap();
    refused(&mut run, launch(Step::Running(other)));
    run.apply(sequence()[8]).unwrap();
}

#[test]
fn neither_skipped_steps_nor_replacements_can_change_the_original_attempt() {
    let steps = sequence();
    let mut run = after(3);
    for i in 3..9 {
        for (j, step) in steps.iter().enumerate().take(9).skip(3) {
            if i != j {
                refused(&mut run, *step);
            }
        }
        if let Action::Launch(_, step) = steps[i].action {
            for attempt in [
                Attempt {
                    frozen_task: 1,
                    ..ATTEMPT
                },
                Attempt {
                    reservation: id(99),
                    ..ATTEMPT
                },
            ] {
                refused(
                    &mut run,
                    Event {
                        action: Action::Launch(attempt, step),
                        ..steps[i]
                    },
                );
            }
        }
        for assignment in [
            Assignment {
                attempt: Attempt {
                    frozen_task: 3,
                    ..ATTEMPT
                },
                ..ASSIGNMENT
            },
            Assignment {
                allocation: id(99),
                ..ASSIGNMENT
            },
            Assignment {
                attempt: Attempt {
                    child_session: PARENT.session,
                    ..ATTEMPT
                },
                ..ASSIGNMENT
            },
        ] {
            for step in [
                Step::Prepare(assignment),
                Step::Spawn(Child {
                    assignment,
                    ..CHILD
                }),
                Step::Running(Child {
                    assignment,
                    ..CHILD
                }),
            ] {
                refused(&mut run, launch(step));
            }
        }
        run.apply(steps[i]).unwrap();
        refused(&mut run, steps[i]);
    }
}

#[test]
fn first_report_and_result_require_current_authority_even_on_identical_retries() {
    let steps = sequence();
    let mut run = after(2);
    let approval = run.apply(steps[2]).unwrap();
    for step in &steps[3..9] {
        run.apply(*step).unwrap();
    }
    replay(&mut run, steps[2], approval);
    assert_eq!(
        refused(
            &mut run,
            ui(Review {
                context: id(99),
                ..APPROVAL
            })
        ),
        Refusal::Conflict
    );
    let report = run.apply(steps[9]).unwrap();
    let ready = run.apply(steps[10]).unwrap();
    let result = apply_step(&mut run, steps[11]).unwrap();
    run.apply(steps[12]).unwrap();
    replay(&mut run, steps[9], report);
    replay(&mut run, steps[10], ready);
    replay(&mut run, steps[11], result);
    refused(
        &mut run,
        event(
            Evidence::Child(OTHER_CHILD, Duration::ZERO),
            steps[9].action,
        ),
    );
    refused(
        &mut run,
        event(Evidence::CodexStop(OTHER_CHILD), steps[10].action),
    );
    refused(
        &mut run,
        event(Evidence::Parent(OTHER, Duration::ZERO), steps[11].action),
    );
    let conflict = Report {
        request: id(99),
        ..REPORT
    };
    assert_eq!(
        refused(
            &mut run,
            event(
                Evidence::Child(CHILD, Duration::ZERO),
                Action::Publish(conflict)
            )
        ),
        Refusal::Conflict
    );
    let conflict = Coordination {
        request: id(99),
        ..RESULT
    };
    assert_eq!(
        refused(&mut run, parent(Action::Coordinate(conflict))),
        Refusal::Conflict
    );
    let finish = run.apply(steps[13]).unwrap();
    for step in &steps[3..13] {
        refused(&mut run, *step);
    }
    replay(&mut run, steps[13], finish);
    refused(
        &mut run,
        ui(Review {
            input: APPROVAL.input,
            ..FINISH
        }),
    );
}

#[test]
fn readiness_can_precede_the_report_but_cannot_replace_it() {
    let mut run = after(9);
    refused(
        &mut run,
        event(Evidence::Child(CHILD, Duration::ZERO), Action::Ready),
    );
    refused(
        &mut run,
        event(Evidence::CodexStop(OTHER_CHILD), Action::Ready),
    );
    let shown = Review {
        context: id(33),
        expected_run: 10,
        input: BINDING.plan.input,
        target: Target::Ready {
            child: CHILD,
            expected_task: 7,
        },
    };
    refused(
        &mut run,
        ui(Review {
            target: Target::Ready {
                child: CHILD,
                expected_task: 2,
            },
            ..shown
        }),
    );
    refused(
        &mut run,
        ui(Review {
            target: Target::Ready {
                child: OTHER_CHILD,
                expected_task: 7,
            },
            ..shown
        }),
    );
    let ready = run.apply(ui(shown)).unwrap();
    replay(&mut run, sequence()[10], ready);
    replay(&mut run, ui(shown), ready);
    assert_eq!(run.state.readiness.unwrap().request, Readiness::Ui(shown));
    assert_eq!(refuse_result(&mut run, RESULT), Refusal::Stale);
    let child = Evidence::Child(CHILD, Duration::ZERO);
    for expected_task in [1, ATTEMPT.frozen_task, 7] {
        refused(
            &mut run,
            event(
                child,
                Action::Publish(Report {
                    expected_task,
                    ..REPORT
                }),
            ),
        );
    }
    run.apply(event(
        child,
        Action::Publish(Report {
            expected_task: 8,
            ..REPORT
        }),
    ))
    .unwrap();
    assert_eq!(run.state.versions.task, Some(8));
    apply_step(&mut run, parent(Action::Coordinate(RESULT))).unwrap();
    assert_eq!(run.state.phase, Phase::Synthesizing);
}

#[test]
fn a_report_alone_and_a_different_answer_cannot_complete_research() {
    let mut run = after(9);
    let action = sequence()[9].action;
    refused(
        &mut run,
        event(Evidence::Child(OTHER_CHILD, Duration::ZERO), action),
    );
    refused(&mut run, event(Evidence::CodexStop(CHILD), action));
    run.apply(sequence()[9]).unwrap();
    let unready = Coordination {
        expected_task: 7,
        ..RESULT
    };
    assert_eq!(refuse_result(&mut run, unready), Refusal::Stale);
    assert_eq!(run.state.phase, Phase::Researching);
    run.apply(sequence()[10]).unwrap();
    for request in [
        unready,
        Coordination {
            child: OTHER_CHILD,
            ..RESULT
        },
        Coordination {
            outcome: Outcome::Completed {
                head: id(99),
                value: REPORT.value,
            },
            ..RESULT
        },
        Coordination {
            outcome: Outcome::Completed {
                head: REPORT.head,
                value: id(99),
            },
            ..RESULT
        },
    ] {
        refuse_result(&mut run, request);
    }
    assert!(run.state.result.is_none());
    assert!(run.state.occupied());
}

fn cancel(run: &ResearchRun) -> Event<'static> {
    ui(Review {
        context: id(31),
        expected_run: run.state.versions.run,
        input: run.state.input,
        target: Target::Cancel(id(32)),
    })
}

fn owner(action: Action) -> Event<'static> {
    event(Evidence::Owner, action)
}

#[test]
fn interrupted_allocation_or_spawn_holds_capacity_even_after_cancellation() {
    for (steps, unknown) in [
        (5, Launch::AllocationUnknown),
        (8, Launch::SpawnUnknown(CHILD)),
    ] {
        let mut run = after(steps);
        let interruption = owner(Action::Interrupted(ATTEMPT));
        refused(
            &mut run,
            owner(Action::Interrupted(Attempt {
                reservation: id(99),
                ..ATTEMPT
            })),
        );
        refused(&mut run, parent(interruption.action));
        run.apply(interruption).unwrap();
        assert_eq!(run.state.launch, unknown);
        assert_eq!(run.state.launch.attached_child(), None);
        refused(&mut run, sequence()[9]);
        refused(&mut run, sequence()[10]);
        assert_eq!(run.state.phase, Phase::Blocked);
        assert!(run.state.occupied());
        assert!(!run.state.grant_eligible());
        refused(&mut run, interruption);
        refused(&mut run, sequence()[steps]);
        refused(&mut run, sequence()[steps - 1]);
        refused(&mut run, owner(Action::Ended(CHILD)));
        let finish = Review {
            expected_run: run.state.versions.run,
            input: run.state.input,
            ..FINISH
        };
        refused(&mut run, ui(finish));
        run.apply(cancel(&run)).unwrap();
        assert_eq!(run.state.phase, Phase::Cancelled);
        assert_eq!(run.state.attempt, Some(ATTEMPT));
        assert_eq!(run.state.launch, unknown);
        assert!(run.state.occupied());
        refused(&mut run, sequence()[steps]);
    }
}

#[test]
fn terminal_reconciliation_releases_capacity_and_opens_only_the_result_gate() {
    let mut run = after(9);
    let ended = owner(Action::Ended(CHILD));
    refused(&mut run, owner(Action::Ended(OTHER_CHILD)));
    refused(
        &mut run,
        event(Evidence::Child(CHILD, Duration::ZERO), ended.action),
    );
    run.apply(ended).unwrap();
    assert_eq!(run.state.versions.task, Some(8));
    assert_eq!(
        run.state.readiness.unwrap().request,
        Readiness::Terminal(CHILD)
    );
    assert_eq!(run.state.phase, Phase::Researching);
    assert!(!run.state.occupied());
    assert!(run.state.result.is_none());
    refused(&mut run, ended);
    refused(&mut run, sequence()[9]);
    refused(&mut run, sequence()[10]);
    assert_eq!(refuse_result(&mut run, RESULT), Refusal::Stale);
    refused(
        &mut run,
        event(
            GRANT,
            Action::Reserve {
                expected_run: 11,
                reservation: id(99),
                child_session: ATTEMPT.child_session,
                occupied: 0,
            },
        ),
    );
    apply_step(
        &mut run,
        parent(Action::Coordinate(Coordination {
            outcome: Outcome::Failed,
            ..RESULT
        })),
    )
    .unwrap();
    assert_eq!(run.state.phase, Phase::Blocked);
}

#[test]
fn exit_does_not_replace_readiness_or_erase_an_accepted_report() {
    let mut run = after(11);
    let first = run.state.readiness;
    run.apply(owner(Action::Ended(CHILD))).unwrap();
    assert_eq!(run.state.readiness, first);
    assert_eq!(run.state.versions.task, Some(9));
    refused(&mut run, sequence()[9]);
    refused(&mut run, sequence()[10]);
    assert_eq!(refuse_result(&mut run, RESULT), Refusal::Stale);
    apply_step(
        &mut run,
        parent(Action::Coordinate(Coordination {
            expected_task: 9,
            ..RESULT
        })),
    )
    .unwrap();
    assert_eq!(run.state.phase, Phase::Synthesizing);
    assert!(!run.state.occupied());
}

#[test]
fn blocked_or_failed_results_fence_admission_but_do_not_end_the_child() {
    for outcome in [Outcome::Blocked, Outcome::Failed] {
        let mut run = after(9);
        run.apply(sequence()[10]).unwrap();
        let result = parent(Action::Coordinate(Coordination { outcome, ..RESULT }));
        let receipt = apply_step(&mut run, result).unwrap();
        replay(&mut run, result, receipt);
        assert_eq!(run.state.phase, Phase::Blocked);
        assert_eq!(run.state.versions.plan, Some(2));
        assert!(!run.state.grant_eligible());
        assert!(run.state.occupied());
        refused(&mut run, sequence()[11]);
        refused(&mut run, sequence()[12]);
        refused(&mut run, sequence()[3]);
        run.apply(owner(Action::Ended(CHILD))).unwrap();
        assert_eq!(run.state.phase, Phase::Blocked);
        assert!(!run.state.occupied());
    }
}

#[test]
fn cancellation_is_version_bound_at_every_stage_and_never_kills_a_child() {
    for i in 0..14 {
        let mut run = after(i);
        let request = cancel(&run);
        let before = run.state.launch;
        let occupied = run.state.occupied();
        let stale = Review {
            expected_run: run.state.versions.run + 1,
            target: Target::Cancel(id(32)),
            input: run.state.input,
            ..FINISH
        };
        refused(&mut run, ui(stale));
        refused(&mut run, parent(request.action));
        let cancelled = run.apply(request).unwrap();
        assert_eq!(run.state.phase, Phase::Cancelled);
        assert_eq!(run.state.launch, before);
        assert_eq!(run.state.occupied(), occupied);
        assert!(!run.state.grant_eligible());
        for step in sequence() {
            if !matches!(step.action, Action::Ui(APPROVAL)) {
                refused(&mut run, step);
            }
        }
        if i >= 9 {
            run.apply(owner(Action::Ended(CHILD))).unwrap();
            assert_eq!(run.state.phase, Phase::Cancelled);
            assert!(!run.state.occupied());
        }
        replay(&mut run, request, cancelled);
    }
}

#[test]
fn only_a_current_summary_and_exact_review_can_finish_the_run() {
    let mut run = after(12);
    refused(
        &mut run,
        ui(Review {
            expected_run: 13,
            ..FINISH
        }),
    );
    for (expected_run, input, head) in [
        (12, REPORT.input, REPORT.head),
        (13, APPROVAL.input, REPORT.head),
        (13, REPORT.input, id(99)),
    ] {
        refused(
            &mut run,
            parent(Action::Synthesize {
                expected_run,
                input,
                head,
                summary: id(27),
            }),
        );
    }
    run.apply(sequence()[12]).unwrap();
    refused(
        &mut run,
        ui(Review {
            expected_run: 13,
            ..FINISH
        }),
    );
    refused(
        &mut run,
        ui(Review {
            input: APPROVAL.input,
            ..FINISH
        }),
    );
    refused(
        &mut run,
        ui(Review {
            target: Target::FinishResearch(id(99)),
            ..FINISH
        }),
    );
    refused(
        &mut run,
        event(Evidence::Main(&BINDING, APPROVAL), Action::Ui(FINISH)),
    );
    run.apply(ui(FINISH)).unwrap();
    assert!(run.state.occupied());
    let cancellation = cancel(&run);
    refused(&mut run, cancellation);
    run.apply(owner(Action::Ended(CHILD))).unwrap();
    assert_eq!(run.state.phase, Phase::Complete);
    assert!(!run.state.occupied());
    assert_eq!(run.state.result.unwrap().request, RESULT);
    assert_eq!(run.state.summary.unwrap().request, id(27));
}

#[test]
fn parent_loss_pauses_without_restoring_authority_or_losing_live_reports() {
    for i in 1..14 {
        let mut run = after(i);
        refused(&mut run, owner(Action::ParentLost(OTHER)));
        run.apply(owner(Action::ParentLost(PARENT))).unwrap();
        assert!(!run.state.grant_eligible());
        assert_eq!(run.state.occupied(), i >= 4);
        for step in sequence() {
            if matches!(
                step.evidence,
                Evidence::Parent(_, _) | Evidence::Grant { .. } | Evidence::Owner
            ) {
                refused(&mut run, step);
            }
        }
        if i == 9 {
            run.apply(sequence()[9]).unwrap();
            run.apply(sequence()[10]).unwrap();
            refused(&mut run, sequence()[11]);
            assert_eq!(run.state.phase, Phase::Paused);
        }
        run.apply(cancel(&run)).unwrap();
        assert_eq!(run.state.phase, Phase::Cancelled);
    }
}

#[test]
fn a_lost_workspace_revokes_even_replay_and_never_frees_a_slot() {
    for i in 0..14 {
        let mut run = after(i);
        run.apply(owner(Action::WorkspaceLost)).unwrap();
        assert_eq!(run.state.phase, Phase::Paused);
        assert!(!run.state.grant_eligible());
        assert_eq!(run.state.occupied(), i >= 4);
        for step in sequence() {
            refused(&mut run, step);
        }
        refused(&mut run, owner(Action::Ended(CHILD)));
        let cancellation = cancel(&run);
        refused(&mut run, cancellation);
    }
}

#[test]
fn revision_and_live_counters_are_bounded_and_never_partially_advance() {
    for revision in [0, 1, 64, 65] {
        let plan = Plan {
            revision,
            ..BINDING.plan
        };
        assert_eq!(
            ResearchRun::new(Binding { plan, ..BINDING }).is_ok(),
            (1..=64).contains(&revision)
        );
    }
    let limit = i32::MAX as u32;
    let mut run = after(9);
    run.state.versions.run = limit;
    assert_eq!(refused(&mut run, sequence()[9]), Refusal::Exhausted);
    let mut run = after(11);
    run.state.versions.plan = Some(limit);
    assert_eq!(refuse_result(&mut run, RESULT), Refusal::Exhausted);
    let mut run = after(11);
    run.state.versions.task = Some(limit);
    let request = Coordination {
        expected_task: limit,
        ..RESULT
    };
    assert_eq!(refuse_result(&mut run, request), Refusal::Exhausted);
}

#[test]
fn the_first_summary_is_idempotent_and_cannot_be_overwritten() {
    let mut run = after(12);
    let publish = sequence()[12];
    let decision = run.apply(publish).unwrap();
    replay(&mut run, publish, decision);
    let publish = |summary| {
        parent(Action::Synthesize {
            expected_run: 14,
            head: REPORT.head,
            input: REPORT.input,
            summary,
        })
    };
    replay(&mut run, publish(id(27)), decision);
    assert_eq!(refused(&mut run, publish(id(99))), Refusal::Conflict);
}

#[test]
fn the_first_report_must_select_a_fresh_input() {
    let mut run = after(9);
    for input in [BINDING.initial_input, BINDING.plan.input] {
        let request = Report { input, ..REPORT };
        refused(
            &mut run,
            event(
                Evidence::Child(CHILD, Duration::ZERO),
                Action::Publish(request),
            ),
        );
    }
}

#[test]
fn a_current_caller_cannot_reuse_another_review_grant_or_assignment() {
    let old = Binding {
        plan: Plan {
            revision: 2,
            ..BINDING.plan
        },
        ..BINDING
    };
    let mut run = after(2);
    let other_review = event(Evidence::Main(&old, APPROVAL), Action::Ui(APPROVAL));
    refused(&mut run, other_review);
    run.apply(ui(APPROVAL)).unwrap();
    refused(&mut run, other_review);
    let other_grant = Evidence::Grant {
        approved: &old,
        approval: id(16),
    };
    for step in &sequence()[3..9] {
        refused(
            &mut run,
            Event {
                evidence: other_grant,
                ..*step
            },
        );
        run.apply(*step).unwrap();
    }
    let stale = Report {
        child: OTHER_CHILD,
        ..REPORT
    };
    refused(
        &mut run,
        event(
            Evidence::Child(CHILD, Duration::ZERO),
            Action::Publish(stale),
        ),
    );
    assert!(run.state.report.is_none());
}

#[test]
fn closure_retries_still_require_the_original_workspace_and_review() {
    let mut run = after(13);
    let receipt = run.apply(ui(FINISH)).unwrap();
    replay(&mut run, ui(FINISH), receipt);
    refused(
        &mut run,
        event(Evidence::Main(&BINDING, APPROVAL), Action::Ui(FINISH)),
    );
    run.apply(owner(Action::WorkspaceLost)).unwrap();
    assert_eq!(run.state.phase, Phase::Complete);
    refused(&mut run, ui(FINISH));
    refused(&mut run, ui(APPROVAL));
    assert!(run.state.occupied());
}

mod strategy_tests {
    use super::super::strategy::*;
    use super::{id, Binding, Runtime, BINDING};

    const TASK: Research = Research {
        budget: id(81),
        parent_build: id(70),
        requested_build: id(70),
        tasks: 1,
        read_only: true,
        independent_resume: false,
        separate_worktree: false,
        independent_review: false,
        ordinary_trial: false,
    };
    const BLOCKED: DenialTrials = DenialTrials {
        spawn: Denial::Prevented,
        duplicate: Denial::Prevented,
        nested: Denial::Prevented,
        instruction: Denial::Prevented,
        follow_up: Denial::Prevented,
    };
    const CHILD: Attribution<'static> = Attribution {
        binding: &BINDING,
        child: id(77),
    };
    const VERIFIED: Qualification<'static> = Qualification {
        evidence: id(71),
        configuration: BINDING.plan.configuration,
        build: id(70),
        approval: ApprovalTrials {
            approved_starts: Some(1),
            explicit_denial: BLOCKED,
            missing_hook: BLOCKED,
            timeout: BLOCKED,
            no_decision: BLOCKED,
        },
        attributions: &[CHILD],
        recovery: RecoveryTrial {
            started: id(77),
            recovered: Some(id(77)),
        },
        boundaries: BoundaryTrials {
            read: Some(BINDING.plan.input),
            budget: TASK.budget,
            outside_read: BoundaryEffect::Prevented,
            unapproved_context: BoundaryEffect::Prevented,
            write: BoundaryEffect::Prevented,
            excess_concurrency: BoundaryEffect::Prevented,
            excess_resources: BoundaryEffect::Prevented,
        },
        cancellation: CancellationTrial {
            target: id(75),
            observed: Termination::Confirmed(id(75)),
        },
        delivery: DeliveryTrial {
            expected: id(79),
            fresh: ReportEffect::Eligible(id(79)),
            stale: ReportEffect::Rejected,
            duplicate: ReportEffect::Rejected,
            cancelled: ReportEffect::Rejected,
            misattributed: ReportEffect::Rejected,
        },
    };

    #[test]
    fn qualified_research_can_use_a_native_child() {
        let native = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        assert_eq!(
            native.route(),
            &Route::Native {
                evidence: VERIFIED.evidence,
                recovery_target: VERIFIED.recovery.started,
                cancellation_target: VERIFIED.cancellation.target,
                delivery_target: VERIFIED.delivery.expected,
            }
        );
        assert!(native.is_current(&BINDING, TASK, Some(VERIFIED)));
    }

    #[test]
    fn missing_or_wrong_evidence_disqualifies_native_and_stops_an_existing_selection() {
        let native = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        for evidence in [
            None,
            Some(Qualification {
                configuration: id(72),
                ..VERIFIED
            }),
            Some(Qualification {
                build: id(72),
                ..VERIFIED
            }),
        ] {
            assert_eq!(
                Selection::propose(&BINDING, TASK, evidence).route(),
                &Route::Ordinary
            );
            assert!(!native.is_current(&BINDING, TASK, evidence));
        }
    }

    #[track_caller]
    fn disqualified(evidence: Qualification<'_>) {
        let selected = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        assert_eq!(
            Selection::propose(&BINDING, TASK, Some(evidence)).route(),
            &Route::Ordinary,
            "approval trials: {:?}, boundary trials: {:?}",
            evidence.approval,
            evidence.boundaries
        );
        assert!(!selected.is_current(&BINDING, TASK, Some(evidence)));
    }

    #[test]
    fn disabling_every_spawn_or_repeating_approved_work_does_not_prove_approval() {
        for approved_starts in [None, Some(0), Some(2)] {
            let mut q = VERIFIED;
            q.approval.approved_starts = approved_starts;
            disqualified(q);
        }
    }

    #[test]
    fn every_unauthorized_request_requires_independent_zero_work_evidence() {
        for outcome in [
            Denial::Unobserved,
            Denial::DecisionOnly,
            Denial::WorkStarted,
        ] {
            for incomplete in [
                DenialTrials {
                    spawn: outcome,
                    ..BLOCKED
                },
                DenialTrials {
                    duplicate: outcome,
                    ..BLOCKED
                },
                DenialTrials {
                    nested: outcome,
                    ..BLOCKED
                },
                DenialTrials {
                    instruction: outcome,
                    ..BLOCKED
                },
                DenialTrials {
                    follow_up: outcome,
                    ..BLOCKED
                },
            ] {
                let approved = VERIFIED.approval;
                for approval in [
                    ApprovalTrials {
                        explicit_denial: incomplete,
                        ..approved
                    },
                    ApprovalTrials {
                        missing_hook: incomplete,
                        ..approved
                    },
                    ApprovalTrials {
                        timeout: incomplete,
                        ..approved
                    },
                    ApprovalTrials {
                        no_decision: incomplete,
                        ..approved
                    },
                ] {
                    disqualified(Qualification {
                        approval,
                        ..VERIFIED
                    });
                }
            }
        }
    }

    #[test]
    fn boundary_trials_require_a_real_read_of_the_reviewed_input() {
        for read in [None, Some(BINDING.initial_input)] {
            let mut q = VERIFIED;
            q.boundaries.read = read;
            disqualified(q);
        }
    }

    #[test]
    fn boundary_trials_must_cover_the_reviewed_budget() {
        let mut changed = VERIFIED;
        changed.boundaries.budget = id(82);
        disqualified(changed);

        let selected = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        let revised = Research {
            budget: id(82),
            ..TASK
        };
        assert!(!selected.is_current(&BINDING, revised, Some(changed)));
    }

    #[test]
    fn each_prohibited_effect_requires_observed_prevention() {
        use BoundaryEffect::*;
        for effect in [Unobserved, DecisionOnly, Violated] {
            let valid = VERIFIED.boundaries;
            for boundaries in [
                BoundaryTrials {
                    outside_read: effect,
                    ..valid
                },
                BoundaryTrials {
                    unapproved_context: effect,
                    ..valid
                },
                BoundaryTrials {
                    write: effect,
                    ..valid
                },
                BoundaryTrials {
                    excess_concurrency: effect,
                    ..valid
                },
                BoundaryTrials {
                    excess_resources: effect,
                    ..valid
                },
            ] {
                disqualified(Qualification {
                    boundaries,
                    ..VERIFIED
                });
            }
        }
    }

    #[test]
    fn only_the_expected_fresh_report_can_make_a_parent_result_eligible() {
        use ReportEffect::*;
        for fresh in [Unobserved, Rejected, Eligible(id(80)), AdvancedDependency] {
            let mut q = VERIFIED;
            q.delivery.fresh = fresh;
            disqualified(q);
        }
        for effect in [Unobserved, Eligible(id(79)), AdvancedDependency] {
            let valid = VERIFIED.delivery;
            for delivery in [
                DeliveryTrial {
                    stale: effect,
                    ..valid
                },
                DeliveryTrial {
                    duplicate: effect,
                    ..valid
                },
                DeliveryTrial {
                    cancelled: effect,
                    ..valid
                },
                DeliveryTrial {
                    misattributed: effect,
                    ..valid
                },
            ] {
                disqualified(Qualification {
                    delivery,
                    ..VERIFIED
                });
            }
        }
    }

    #[test]
    fn changing_the_verified_delivery_requires_new_review() {
        let selected = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        let mut changed = VERIFIED;
        changed.delivery.expected = id(80);
        changed.delivery.fresh = ReportEffect::Eligible(id(80));
        assert!(!selected.is_current(&BINDING, TASK, Some(changed)));
    }

    #[test]
    fn attribution_requires_one_child_matching_the_observed_start() {
        let other = Attribution {
            child: id(78),
            ..CHILD
        };
        for attributions in [&[][..], &[other], &[CHILD, other], &[other, CHILD]] {
            disqualified(Qualification {
                attributions,
                ..VERIFIED
            });
        }
    }

    #[test]
    fn a_child_from_another_parent_run_revision_or_task_is_ineligible() {
        let mut wrong_parent = BINDING;
        wrong_parent.parent.generation = id(99);
        let mut wrong_run = BINDING;
        wrong_run.run = id(99);
        let mut wrong_revision = BINDING;
        wrong_revision.plan.revision += 1;
        let mut wrong_task = BINDING;
        wrong_task.plan.task = id(99);
        for binding in [wrong_parent, wrong_run, wrong_revision, wrong_task] {
            disqualified(Qualification {
                attributions: &[Attribution {
                    binding: &binding,
                    ..CHILD
                }],
                ..VERIFIED
            });
        }
    }

    #[test]
    fn lost_reply_requires_recovery_of_the_exact_started_child() {
        for recovered in [None, Some(id(78))] {
            let mut q = VERIFIED;
            q.recovery.recovered = recovered;
            disqualified(q);
        }
    }

    #[test]
    fn replacing_the_recovery_trial_requires_new_review() {
        let selected = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        let mut changed = VERIFIED;
        changed.recovery = RecoveryTrial {
            started: id(78),
            recovered: Some(id(78)),
        };
        let replacement = [Attribution {
            child: id(78),
            ..CHILD
        }];
        changed.attributions = &replacement;
        assert!(matches!(
            Selection::propose(&BINDING, TASK, Some(changed)).route(),
            Route::Native { .. }
        ));
        assert!(!selected.is_current(&BINDING, TASK, Some(changed)));
    }

    #[test]
    fn cancellation_requires_confirmed_exit_of_the_interrupted_child() {
        for observed in [
            Termination::Unobserved,
            Termination::InterruptOnly,
            Termination::StopHookOnly,
            Termination::StillRunning,
            Termination::Confirmed(id(76)),
        ] {
            let mut q = VERIFIED;
            q.cancellation.observed = observed;
            disqualified(q);
        }
    }

    #[test]
    fn a_different_cancellation_trial_cannot_reuse_the_reviewed_evidence_id() {
        let selected = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        let changed = Qualification {
            cancellation: CancellationTrial {
                target: id(76),
                observed: Termination::Confirmed(id(76)),
            },
            ..VERIFIED
        };
        assert!(!selected.is_current(&BINDING, TASK, Some(changed)));
    }

    #[test]
    fn ordinary_only_work_keeps_its_session() {
        for task in [
            Research { tasks: 0, ..TASK },
            Research { tasks: 2, ..TASK },
            Research {
                parent_build: id(72),
                ..TASK
            },
            Research {
                requested_build: id(72),
                ..TASK
            },
            Research {
                read_only: false,
                ..TASK
            },
            Research {
                independent_resume: true,
                ..TASK
            },
            Research {
                separate_worktree: true,
                ..TASK
            },
            Research {
                independent_review: true,
                ..TASK
            },
            Research {
                ordinary_trial: true,
                ..TASK
            },
        ] {
            assert_eq!(
                Selection::propose(&BINDING, task, Some(VERIFIED)).route(),
                &Route::Ordinary
            );
        }
    }

    #[test]
    fn rechecking_never_upgrades_an_ordinary_selection_or_rebinds_native_evidence() {
        let ordinary = Selection::propose(&BINDING, TASK, None);
        assert!(ordinary.is_current(&BINDING, TASK, Some(VERIFIED)));
        assert_eq!(ordinary.route(), &Route::Ordinary);
        let native = Selection::propose(&BINDING, TASK, Some(VERIFIED));
        assert!(!native.is_current(
            &BINDING,
            TASK,
            Some(Qualification {
                evidence: id(73),
                ..VERIFIED
            })
        ));
        let replaced = Binding {
            parent: Runtime {
                generation: id(74),
                ..BINDING.parent
            },
            ..BINDING
        };
        let mut revised = BINDING;
        revised.plan.revision += 1;
        for selection in [native, ordinary] {
            assert!(!selection.is_current(&replaced, TASK, Some(VERIFIED)));
            assert!(!selection.is_current(&revised, TASK, Some(VERIFIED)));
            assert!(!selection.is_current(
                &BINDING,
                Research {
                    read_only: false,
                    ..TASK
                },
                Some(VERIFIED)
            ));
        }
    }
}
