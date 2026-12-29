use super::*;

fn attempt(at: Duration, report: Report) -> Event<'static> {
    event(Evidence::Child(CHILD, at), Action::Publish(report))
}

#[test]
fn report_attempts_expire_individually_before_receipt_lookup() {
    let mut run = after(9);
    let start = Duration::from_secs(5);
    let receipt = run.apply(attempt(start, REPORT)).unwrap();
    for second in 1..10 {
        replay(
            &mut run,
            attempt(start + Duration::from_secs(second), REPORT),
            receipt,
        );
    }
    let conflict = Report {
        request: id(98),
        ..REPORT
    };
    let first_expiry = start + Duration::from_secs(60);
    for request in [REPORT, conflict] {
        assert_eq!(
            refused(
                &mut run,
                attempt(first_expiry - Duration::from_nanos(1), request)
            ),
            Refusal::RateLimited
        );
    }
    // The first free slot is consumed even by a conflicting retry.
    assert_eq!(
        refused(&mut run, attempt(first_expiry, conflict)),
        Refusal::Conflict
    );
    assert_eq!(
        refused(&mut run, attempt(first_expiry, REPORT)),
        Refusal::RateLimited
    );
    replay(
        &mut run,
        attempt(first_expiry + Duration::from_secs(1), REPORT),
        receipt,
    );
}

#[test]
fn only_the_authenticated_child_is_charged_for_rejected_reports() {
    let mut run = after(9);
    let request = attempt(Duration::ZERO, REPORT);
    let stale_child = event(Evidence::Child(OTHER_CHILD, Duration::ZERO), request.action);
    let stale_report = Report {
        expected_task: 0,
        ..REPORT
    };
    for _ in 0..10 {
        assert_eq!(refused(&mut run, stale_child), Refusal::Unauthorized);
    }
    for _ in 0..9 {
        assert_eq!(
            refused(&mut run, attempt(Duration::ZERO, stale_report)),
            Refusal::Stale
        );
    }
    // A claimed child in the report cannot choose another window.
    let mislabelled = Report {
        child: OTHER_CHILD,
        ..REPORT
    };
    assert_eq!(
        refused(&mut run, attempt(Duration::ZERO, mislabelled)),
        Refusal::Unauthorized
    );
    assert_eq!(refused(&mut run, request), Refusal::RateLimited);
    assert!(run.state.report.is_none());
    assert_eq!(refused(&mut run, stale_child), Refusal::Unauthorized);
    let receipt = run.apply(attempt(Duration::from_secs(60), REPORT)).unwrap();
    assert_eq!(receipt.versions.run, 11);
}

#[test]
fn a_full_report_window_cannot_block_control_or_outlive_revocation() {
    let controls: [fn(&ResearchRun) -> Event<'static>; 3] = [
        |_| owner(Action::Ended(CHILD)),
        |_| owner(Action::WorkspaceLost),
        cancel,
    ];
    for control in controls {
        let mut run = after(9);
        let request = attempt(Duration::ZERO, REPORT);
        let receipt = run.apply(request).unwrap();
        for _ in 1..10 {
            replay(&mut run, request, receipt);
        }
        assert_eq!(refused(&mut run, request), Refusal::RateLimited);
        run.apply(control(&run)).unwrap();
        assert_eq!(refused(&mut run, request), Refusal::Unauthorized);
        assert_eq!(
            refused(&mut run, attempt(Duration::from_secs(60), REPORT)),
            Refusal::Unauthorized
        );
    }
}

#[test]
fn parent_loss_keeps_the_live_childs_request_window() {
    let mut run = after(9);
    let request = attempt(Duration::ZERO, REPORT);
    let receipt = run.apply(request).unwrap();
    for _ in 1..10 {
        replay(&mut run, request, receipt);
    }
    run.apply(owner(Action::ParentLost(PARENT))).unwrap();
    assert_eq!(run.state.phase, Phase::Paused);
    assert_eq!(refused(&mut run, request), Refusal::RateLimited);
    replay(&mut run, attempt(Duration::from_secs(60), REPORT), receipt);
}

#[test]
fn clock_regression_cannot_reopen_a_report_window() {
    let mut run = after(9);
    let accepted = Duration::from_secs(90);
    let receipt = run.apply(attempt(accepted, REPORT)).unwrap();
    assert_eq!(
        refused(&mut run, attempt(Duration::ZERO, REPORT)),
        Refusal::Stale
    );
    for _ in 1..10 {
        replay(&mut run, attempt(accepted, REPORT), receipt);
    }
    assert_eq!(
        refused(&mut run, attempt(accepted, REPORT)),
        Refusal::RateLimited
    );
}
