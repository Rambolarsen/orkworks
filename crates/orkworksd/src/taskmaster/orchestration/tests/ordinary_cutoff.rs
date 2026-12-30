//! Drive the original bridge and waiter through the real report transition.
//! The interruption runs after dropping both registry guards.
use super::*;
use crate::session_application::research_bridge::start::Checkpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Interruption {
    Stop,
    Cancel,
    Exit,
    WaiterLost,
}

const INTERRUPTIONS: [Interruption; 4] = [
    Interruption::Stop,
    Interruption::Cancel,
    Interruption::Exit,
    Interruption::WaiterLost,
];

impl Fixture {
    fn submit(&self) -> Event<'_> {
        self.event(
            Evidence::Child(self.child, Duration::ZERO),
            Action::Publish(Report {
                child: self.child,
                ..REPORT
            }),
        )
    }
}

async fn interrupt_report(cause: Interruption, at: Option<Checkpoint>) {
    let (f, mut run, mut peer) = running_child().await;
    let mut waiter = Some(peer.start_waiter());
    let request = f.submit();
    let replay = at == Some(Checkpoint::Replay);
    if replay {
        peer.observe_report(|observed| {
            let reply = run.apply_report(request, observed).unwrap().unwrap();
            assert_eq!(reply.versions.run, 11);
            Some(())
        })
        .await
        .unwrap();
    }

    let start = run
        .parent_events(&f.binding, f.binding.parent)
        .snapshot()
        .unwrap();
    let interrupt: Box<dyn FnOnce()> = match cause {
        Interruption::Stop => Box::new(peer.stop()),
        Interruption::Cancel => {
            let owner = run.report_revoker.clone().unwrap();
            Box::new(move || owner.close())
        }
        Interruption::Exit => {
            let handle = waiter.take().unwrap();
            Box::new(move || handle.exit())
        }
        Interruption::WaiterLost => {
            let handle = waiter.take().unwrap();
            Box::new(move || drop(handle))
        }
    };
    let before = run.state.clone();
    let settle = match at {
        None => false,
        Some(Checkpoint::Reserved) => cause == Interruption::Exit,
        Some(Checkpoint::Decided) => cause != Interruption::WaiterLost,
        Some(Checkpoint::Installed | Checkpoint::Replay) => true,
    };
    peer.observe_report(|observed| {
        let observed = if let Some(point) = at {
            observed.interrupt(point, interrupt)
        } else {
            interrupt();
            observed
        };
        let reply = run.apply_report(request, observed);
        if settle {
            assert_eq!(reply, Ok(None), "{cause:?} at {at:?}");
        } else {
            assert_eq!(reply, Err(Refusal::Unauthorized), "{cause:?} at {at:?}");
        }
        Some(())
    })
    .await
    .unwrap();

    let delivery = run
        .parent_events(&f.binding, f.binding.parent)
        .wait(start.cursor(), Duration::ZERO, 0)
        .unwrap();
    if settle && !replay {
        let events::Reply::Changed(hints) = delivery else {
            panic!("missing installed report")
        };
        assert_eq!(
            hints,
            [events::Hint {
                cursor: 10,
                run: 11,
                notice: events::Notice::Report(REPORT.head)
            }]
        );
        let recorded = run.state.report.unwrap();
        assert_eq!(
            recorded.request,
            Report {
                child: f.child,
                ..REPORT
            }
        );
        assert_eq!(
            recorded.decision.versions,
            Versions {
                run: 11,
                ..before.versions
            }
        );
        assert_eq!(run.state.input, REPORT.input);
        assert!(run.state.readiness.is_none() && run.state.result.is_none());
    } else {
        assert!(matches!(delivery, events::Reply::NoChange));
        assert_eq!(run.state, before);
    }
    assert!(run.state.occupied());
    let after = run.state.clone();
    // Even an exact retry cannot read a stored receipt after closure.
    peer.observe_report(|observed| {
        assert_eq!(
            run.apply_report(request, observed),
            Err(Refusal::Unauthorized)
        );
        Some(())
    })
    .await
    .unwrap();
    assert_eq!(run.state, after);
    assert_eq!(
        run.report_requests.admitted.len(),
        usize::from(at.is_some()) + usize::from(replay)
    );
}

#[tokio::test]
async fn publication_and_replay_require_the_runs_own_cancellation_handle() {
    let (f, mut run, mut peer) = running_child().await;
    let (other, mut foreign, mut independent) = running_child().await;
    let original = peer.start_waiter();
    let unrelated = independent.start_waiter();
    for replay in [false, true] {
        let before = run.state.clone();
        let admitted = run.report_requests.admitted.len();
        let owner = run.report_revoker.take().unwrap();
        for handle in [None, foreign.report_revoker.clone()] {
            run.report_revoker = handle;
            peer.observe_report(|observed| {
                assert_eq!(
                    run.apply_report(f.submit(), observed),
                    Err(Refusal::Unauthorized)
                );
                Some(())
            })
            .await
            .unwrap();
            assert_eq!(run.state, before);
            assert_eq!(run.report_requests.admitted.len(), admitted);
            assert!(!original.revoked() && !unrelated.revoked());
        }
        run.report_revoker = Some(owner);
        peer.observe_report(|observed| {
            let receipt = run.apply_report(f.submit(), observed).unwrap().unwrap();
            assert_eq!(receipt.versions.run, 11);
            Some(())
        })
        .await
        .unwrap();
        if replay {
            assert_eq!(run.state, before);
        }
    }
    independent
        .observe_report(|observed| {
            assert!(foreign
                .apply_report(other.submit(), observed)
                .unwrap()
                .is_some());
            Some(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn closure_before_admission_denies_the_report_without_spending_a_request() {
    for cause in INTERRUPTIONS {
        interrupt_report(cause, None).await;
    }
}

#[tokio::test]
async fn after_reservation_only_natural_exit_can_precede_the_decision() {
    for cause in INTERRUPTIONS {
        interrupt_report(cause, Some(Checkpoint::Reserved)).await;
    }
}

#[tokio::test]
async fn a_winning_decision_preserves_the_report_but_never_masks_waiter_loss() {
    for cause in INTERRUPTIONS {
        interrupt_report(cause, Some(Checkpoint::Decided)).await;
    }
}

#[tokio::test]
async fn closure_after_install_keeps_the_receipt_and_withholds_the_response() {
    for cause in INTERRUPTIONS {
        interrupt_report(cause, Some(Checkpoint::Installed)).await;
    }
}

#[tokio::test]
async fn closing_after_a_receipt_lookup_suppresses_the_replay_response() {
    for cause in INTERRUPTIONS {
        interrupt_report(cause, Some(Checkpoint::Replay)).await;
    }
}
