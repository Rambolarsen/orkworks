use super::*;
use crate::session_application::research_bridge::start::{
    simulate, Observation, SimulatedRun, Stage,
};

#[path = "ordinary_cutoff.rs"]
mod cutoff;

#[derive(Clone, Copy)]
struct Fixture {
    binding: Binding,
    review: Review,
    approval: Id,
    child: Child,
}

impl Fixture {
    fn from_delivery(observation: &Observation<'_>) -> Self {
        let (stage, verified, generation) = observation.parts();
        assert!(stage == Stage::Delivered);
        let key = &verified.startup;
        let plan = Plan {
            definition: Id(key.definition),
            revision: key.revision,
            input: Id(key.input),
            configuration: Id(key.configuration),
            task: Id(key.task),
            destination: Id(key.destination),
        };
        let approval = Id(key.approval);
        let mut bytes = [0; 32];
        hex::decode_to_slice(generation, &mut bytes).unwrap();
        Self {
            binding: Binding {
                run: Id(key.run),
                workspace: Id(key.workspace),
                sidecar: Id(key.sidecar),
                repository: Id(key.repository),
                source_tree: Id(key.source_tree),
                parent: Runtime {
                    session: Id(key.parent),
                    generation: Id(key.parent_generation),
                },
                plan,
                ..BINDING
            },
            review: Review {
                input: plan.input,
                target: Target::Approve(approval),
                context: Id(key.context),
                ..APPROVAL
            },
            approval,
            child: Child {
                assignment: Assignment {
                    attempt: Attempt {
                        reservation: Id(key.reservation),
                        child_session: Id(key.child),
                        frozen_task: 2,
                    },
                    allocation: Id(key.allocation),
                    attachment: Id(key.attachment),
                },
                generation: Id(bytes),
            },
        }
    }

    fn event<'a>(&'a self, evidence: Evidence<'a>, action: Action) -> Event<'a> {
        Event {
            current: &self.binding,
            evidence,
            action,
            startup: None,
        }
    }

    fn grant(&self, action: Action) -> Event<'_> {
        self.event(
            Evidence::Grant {
                approved: &self.binding,
                approval: self.approval,
            },
            action,
        )
    }

    fn prefix(&self) -> [Event<'_>; 7] {
        let parent = self.binding.parent;
        let assignment = self.child.assignment;
        let attempt = assignment.attempt;
        [
            self.event(Evidence::Owner, Action::AttachParent(parent)),
            self.event(
                Evidence::Parent(parent, Duration::ZERO),
                Action::Propose { expected_run: 2 },
            ),
            self.event(
                Evidence::Main(&self.binding, self.review),
                Action::Ui(self.review),
            ),
            self.grant(Action::Reserve {
                expected_run: 4,
                reservation: attempt.reservation,
                child_session: attempt.child_session,
                occupied: 0,
            }),
            self.grant(Action::Launch(attempt, Step::Allocate)),
            self.grant(Action::Launch(
                attempt,
                Step::Allocated(assignment.allocation),
            )),
            self.grant(Action::Launch(attempt, Step::Prepare(assignment))),
        ]
    }

    fn prepared(&self) -> ResearchRun {
        let mut run = ResearchRun::new(self.binding).unwrap();
        for event in self.prefix() {
            run.apply(event).unwrap();
        }
        assert_eq!(
            run.state.versions,
            Versions {
                run: 8,
                plan: Some(2),
                task: Some(5)
            }
        );
        run
    }

    fn proposed<'a>(&'a self, observation: &'a Observation<'a>) -> Event<'a> {
        let step = match observation.parts().0 {
            Stage::Delivered => Step::Spawn(self.child),
            Stage::Started => Step::Running(self.child),
        };
        self.grant(Action::Launch(self.child.assignment.attempt, step))
            .with_observation(observation)
    }

    fn deny_child_actions(&self, run: &mut ResearchRun) {
        let report = Report {
            child: self.child,
            expected_task: run.state.versions.task.unwrap(),
            ..REPORT
        };
        refused(
            run,
            self.event(
                Evidence::Child(self.child, Duration::ZERO),
                Action::Publish(report),
            ),
        );
        refused(
            run,
            self.event(Evidence::CodexStop(self.child), Action::Ready),
        );
        refused(run, self.event(Evidence::Owner, Action::Ended(self.child)));
        assert!(run.state.occupied());
        assert!(run.state.report.is_none() && run.state.readiness.is_none());
    }
}

#[tokio::test]
async fn only_a_delivered_original_and_its_separate_start_can_run() {
    let mut active = None;
    simulate(|observation| {
        let (f, run) = active.get_or_insert_with(|| {
            let f = Fixture::from_delivery(observation);
            (f, f.prepared())
        });
        let event = f.proposed(observation);
        let stale = Binding {
            lease: id(98),
            ..f.binding
        };
        assert_eq!(
            refused(
                run,
                Event {
                    current: &stale,
                    ..event
                }
            ),
            Refusal::Stale
        );
        refused(
            run,
            Event {
                evidence: Evidence::Grant {
                    approved: &stale,
                    approval: f.approval,
                },
                ..event
            },
        );
        refused(
            run,
            Event {
                evidence: Evidence::Grant {
                    approved: &f.binding,
                    approval: id(99),
                },
                ..event
            },
        );
        refused(
            run,
            Event {
                startup: None,
                ..event
            },
        );
        f.deny_child_actions(run);
        run.apply(event).unwrap();
        refused(run, event);
        assert_eq!(run.state.attempt.unwrap().frozen_task, 2);
        if observation.parts().0 == Stage::Delivered {
            assert_eq!(run.state.launch, Launch::Spawning(f.child));
            assert_eq!(
                run.state.versions,
                Versions {
                    run: 9,
                    plan: Some(2),
                    task: Some(6)
                }
            );
            f.deny_child_actions(run);
        }
        Some(())
    })
    .await
    .unwrap();
    let (f, mut run) = active.unwrap();
    assert_eq!(run.state.launch, Launch::Running(f.child));
    assert_eq!(
        run.state.versions,
        Versions {
            run: 10,
            plan: Some(2),
            task: Some(7)
        }
    );
    assert!(run.state.occupied() && run.state.report.is_none() && run.state.readiness.is_none());
    let report = Report {
        child: f.child,
        ..REPORT
    };
    assert_eq!(
        refused(
            &mut run,
            f.event(
                Evidence::Child(f.child, Duration::ZERO),
                Action::Publish(report)
            )
        ),
        Refusal::Unauthorized
    );
}

async fn running_child() -> (Fixture, ResearchRun, SimulatedRun) {
    let mut active = None;
    let peer = simulate(|observation| {
        let (f, run) = active.get_or_insert_with(|| {
            let f = Fixture::from_delivery(observation);
            (f, f.prepared())
        });
        run.apply(f.proposed(observation)).unwrap();
        Some(())
    })
    .await
    .unwrap();
    let (f, run) = active.unwrap();
    (f, run, peer)
}

#[tokio::test]
async fn a_running_child_without_an_active_waiter_cannot_report() {
    let (f, mut run, mut peer) = running_child().await;
    let before = run.state.clone();
    let event = f.event(
        Evidence::Child(f.child, Duration::ZERO),
        Action::Publish(Report {
            child: f.child,
            ..REPORT
        }),
    );
    peer.observe_report(|observed| {
        assert_eq!(
            run.apply_report(event, observed),
            Err(Refusal::Unauthorized)
        );
        Some(())
    })
    .await
    .unwrap();
    assert_eq!(run.state, before);
    assert!(run.report_requests.admitted.is_empty());
}

#[tokio::test]
async fn only_a_current_cancellation_closes_the_original_report_waiter() {
    let (f, mut run, peer) = running_child().await;
    let original = peer.start_waiter();
    let other = simulate(|_| Some(())).await.unwrap();
    let independent = other.start_waiter();
    let cancel = |expected_run| {
        let review = Review {
            context: id(31),
            expected_run,
            input: f.binding.plan.input,
            target: Target::Cancel(id(32)),
        };
        f.event(Evidence::Main(&f.binding, review), Action::Ui(review))
    };
    assert_eq!(refused(&mut run, cancel(9)), Refusal::Stale);
    assert!(!original.revoked());
    let receipt = run.apply(cancel(10)).unwrap();
    assert!(original.revoked());
    assert!(run.state.occupied());
    assert_eq!(run.state.phase, Phase::Cancelled);
    replay(&mut run, cancel(10), receipt);
    assert!(!independent.revoked());
}

#[tokio::test]
async fn the_original_running_child_can_report_and_replay_through_research_finish() {
    let (f, mut run, mut peer) = running_child().await;
    let waiter = peer.start_waiter();
    let parent = f.binding.parent;
    let start = run.parent_events(&f.binding, parent).snapshot().unwrap();
    assert!(start.report().is_none() && !start.ready());
    let events::Reply::Pending(ticket) = run
        .parent_events(&f.binding, parent)
        .wait(start.cursor(), Duration::ZERO, 30)
        .unwrap()
    else {
        panic!("expected a pending parent wait")
    };
    let report = Report {
        child: f.child,
        ..REPORT
    };
    let event = f.event(
        Evidence::Child(f.child, Duration::ZERO),
        Action::Publish(report),
    );
    let mut other = simulate(|_| Some(())).await.unwrap();
    let other_waiter = other.start_waiter();
    let before = run.state.clone();
    other
        .observe_report(|observed| {
            assert_eq!(
                run.apply_report(event, observed),
                Err(Refusal::Unauthorized)
            );
            Some(())
        })
        .await
        .unwrap();
    assert_eq!(run.state, before);

    // A fresh observation authenticates the caller even when its report
    // names a different child. Only this rejection counts as request one.
    let mislabelled = Event {
        action: Action::Publish(Report {
            child: OTHER_CHILD,
            ..report
        }),
        ..event
    };
    peer.observe_report(|observed| {
        assert_eq!(
            run.apply_report(mislabelled, observed),
            Err(Refusal::Unauthorized)
        );
        Some(())
    })
    .await
    .unwrap();
    assert_eq!(run.state, before);

    peer.observe_report(|observed| {
        let reply = run.apply_report(event, observed).unwrap().unwrap();
        assert_eq!(run.state.report.as_ref().unwrap().decision, reply);
        Some(())
    })
    .await
    .unwrap();
    let receipt = run.state.report.unwrap().decision;
    assert_eq!(receipt.versions.run, 11);
    assert!(run.state.readiness.is_none() && run.state.result.is_none());
    let events::Reply::Changed(hints) = run
        .parent_events(&f.binding, parent)
        .poll(ticket, Duration::from_secs(1))
        .unwrap()
    else {
        panic!("expected one committed report")
    };
    assert_eq!(
        hints,
        [events::Hint {
            cursor: 10,
            run: 11,
            notice: events::Notice::Report(report.head)
        }]
    );
    let early = run.parent_events(&f.binding, parent).snapshot().unwrap();
    assert!(!early.ready());
    run.apply(f.event(Evidence::CodexStop(f.child), Action::Ready))
        .unwrap();
    let ready = run.state.clone();
    assert_eq!(refused(&mut run, event), Refusal::Unauthorized);
    for attempt in 3..=11 {
        peer.observe_report(|observed| {
            let result = run.apply_report(event, observed);
            if attempt <= 10 {
                assert_eq!(result, Ok(Some(receipt)));
            } else {
                assert_eq!(result, Err(Refusal::RateLimited));
            }
            Some(())
        })
        .await
        .unwrap();
    }
    assert_eq!(run.state, ready);

    let events::Reply::Changed(hints) = run
        .parent_events(&f.binding, parent)
        .wait(early.cursor(), Duration::from_secs(2), 0)
        .unwrap()
    else {
        panic!("expected readiness without duplicate reports")
    };
    assert_eq!(
        hints,
        [events::Hint {
            cursor: 11,
            run: 12,
            notice: events::Notice::Ready(f.binding.plan.task)
        }]
    );
    let read = run.parent_events(&f.binding, parent).snapshot().unwrap();
    let delivered = read.report().unwrap();
    assert!(read.ready());
    run.apply(f.event(
        Evidence::Collected(parent, Duration::ZERO, &read),
        Action::Coordinate(Coordination {
            child: read.child().unwrap(),
            expected_task: read.task_version().unwrap(),
            request: RESULT.request,
            outcome: Outcome::Completed {
                head: delivered.head,
                value: delivered.value,
            },
        }),
    ))
    .unwrap();
    run.apply(f.event(
        Evidence::Parent(parent, Duration::ZERO),
        Action::Synthesize {
            expected_run: 13,
            input: delivered.input,
            head: delivered.head,
            summary: id(27),
        },
    ))
    .unwrap();
    run.apply(f.event(Evidence::Main(&f.binding, FINISH), Action::Ui(FINISH)))
        .unwrap();
    assert_eq!(run.state.phase, Phase::Complete);
    assert!(waiter.revoked());
    assert!(!other_waiter.revoked());
    assert!(!run.state.grant_eligible());
    assert!(run.state.occupied());
}

#[tokio::test]
async fn a_coherent_but_different_run_or_assignment_cannot_use_delivery() {
    let changes: &[fn(&mut Fixture)] = &[
        |f| f.binding.run = id(99),
        |f| f.binding.workspace = id(99),
        |f| f.binding.sidecar = id(99),
        |f| f.binding.repository = id(99),
        |f| f.binding.source_tree = id(99),
        |f| f.binding.parent.session = id(99),
        |f| f.binding.parent.generation = id(99),
        |f| f.binding.plan.definition = id(99),
        |f| f.binding.plan.revision = 2,
        |f| {
            f.binding.plan.input = id(99);
            f.review.input = id(99);
        },
        |f| f.binding.plan.configuration = id(99),
        |f| f.binding.plan.task = id(99),
        |f| f.binding.plan.destination = id(99),
        |f| f.review.context = id(99),
        |f| {
            f.approval = id(99);
            f.review.target = Target::Approve(id(99));
        },
        |f| f.child.assignment.attempt.reservation = id(99),
        |f| f.child.assignment.attempt.child_session = id(99),
        |f| f.child.assignment.allocation = id(99),
        |f| f.child.assignment.attachment = id(99),
        |f| f.child.generation = id(99),
    ];
    let mut checked = 0;
    let result = simulate(|observation| {
        let original = Fixture::from_delivery(observation);
        for change in changes {
            let mut other = original;
            change(&mut other);
            let mut run = other.prepared();
            assert_eq!(
                refused(&mut run, other.proposed(observation)),
                Refusal::Unauthorized
            );
            checked += 1;
        }
        None
    })
    .await;
    assert!(result.is_none());
    assert_eq!(checked, changes.len());
}

#[tokio::test]
async fn interrupted_intent_keeps_capacity_even_when_the_original_success_arrives() {
    let mut pending = None;
    let mut late = false;
    let result = simulate(|observation| {
        if observation.parts().0 == Stage::Delivered {
            let f = Fixture::from_delivery(observation);
            let mut run = f.prepared();
            run.apply(f.proposed(observation)).unwrap();
            run.apply(f.event(
                Evidence::Owner,
                Action::Interrupted(f.child.assignment.attempt),
            ))
            .unwrap();
            pending = Some((f, run));
            return Some(());
        }
        let (f, run) = pending.as_mut().unwrap();
        late = true;
        assert_eq!(run.state.phase, Phase::Blocked);
        assert_eq!(run.state.launch, Launch::SpawnUnknown(f.child));
        refused(run, f.proposed(observation));
        refused(
            run,
            f.grant(Action::Reserve {
                expected_run: run.state.versions.run,
                reservation: id(99),
                child_session: id(98),
                occupied: 0,
            }),
        );
        f.deny_child_actions(run);
        None
    })
    .await;
    assert!(result.is_none() && late);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn retained_delivery_cannot_open_the_one_file_trial() {
    use crate::held_dir::HeldDir;
    use sha2::{Digest, Sha256};

    let root = tempfile::tempdir().unwrap();
    let line = b"0123456789abcdef0123456789abcdef\n";
    std::fs::write(root.path().join("challenge.txt"), line).unwrap();
    let mut checked = false;
    let result = simulate(|observation| {
        let f = Fixture::from_delivery(observation);
        let scope = challenge::ChallengeScope {
            binding: f.binding,
            parent_attachment: id(86),
            startup: id(87),
            group: id(88),
            digest: Id(Sha256::digest(line).into()),
            report: challenge::ReportScope {
                plan_id: id(81),
                question_id: id(82),
                reference_id: id(83),
                revision: id(84),
                reservation_id: id(85),
                reservation: f.child.assignment.attempt.reservation,
            },
        };
        let mut trial = challenge::Trial::new(scope.clone()).unwrap();
        for event in f.prefix() {
            if matches!(event.action, Action::Launch(_, Step::Prepare(_))) {
                trial.prepare_fixture(scope.clone(), event);
            } else {
                trial.apply(event, None).unwrap();
            }
        }
        let directory = HeldDir::open(root.path()).unwrap();
        assert_eq!(
            trial.apply(f.proposed(observation), Some(directory)),
            Err(Refusal::Unauthorized)
        );
        checked = true;
        None
    })
    .await;
    assert!(result.is_none() && checked);
}
