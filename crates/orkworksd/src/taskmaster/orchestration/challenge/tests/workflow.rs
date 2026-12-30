//! The isolated workflow preview may show these observations, never the
//! underlying challenge, request bytes, runtime identities or review.
use super::*;

fn frame(event: &str, f: &Fixture, trial: &Trial) -> Value {
    let state = &trial.run.state;
    let child = match state.launch {
        Launch::None => "planned",
        Launch::Reserved => "starting",
        Launch::Running(c) if c == f.child => "session",
        Launch::Ended(c) if c == f.child => "remembered",
        _ => panic!("unexpected child at {event}"),
    };
    let matched = state.result.is_some_and(|r| {
        r.request.child == f.child
            && matches!(r.request.outcome, Outcome::Completed { head, value }
                if state.report.is_some_and(|report| report.request.head == head)
                    && value == digest(&f.line[..32]))
    });
    json!({
        "event": event, "run": state.versions.run, "task": state.versions.task,
        "child": child, "occupied": state.occupied(), "grant": state.has_grant(f.approval),
        "reported": state.report.is_some(), "ready": state.readiness.is_some(),
        "matched": matched, "summary": state.summary.is_some(), "finished": state.phase == Phase::Complete
    })
}

fn replay(f: &Fixture, previous_report: Option<&[u8]>) -> (Vec<Value>, Vec<u8>) {
    let mut trial = f.after(2);
    let launch = f.launch();
    let mut early = launch[3];
    let Action::Reserve { expected_run, .. } = &mut early.action else {
        panic!("expected the reservation")
    };
    *expected_run = trial.run.state.versions.run;
    assert_eq!(deny_step(&mut trial, early, None), Refusal::Unauthorized);
    let mut steps = vec![frame("proposal", f, &trial)];
    f.apply_launch(&mut trial, launch[2]);
    steps.push(frame("approval", f, &trial));
    f.apply_launch(&mut trial, launch[3]);
    steps.push(frame("reservation", f, &trial));
    for event in &launch[4..] {
        f.apply_launch(&mut trial, *event);
    }
    let digits = trial.read(f.admission(&f.open())).unwrap();
    assert!(digits == f.line[..32]);
    steps.push(frame("read", f, &trial));

    if let Some(previous) = previous_report {
        // Use the actual accepted bytes from the first run, with the current
        // child's credentials. A version comparison alone would admit them.
        let version = f.snapshot(&mut trial).task_version().unwrap();
        let request: Value = serde_json::from_slice(previous).unwrap();
        assert_eq!(request["expectedTaskVersion"], version);
        assert_eq!(
            deny_report(&mut trial, f.submission(previous), Some(f.open())),
            Refusal::Unauthorized
        );
        steps.push(frame("previous", f, &trial));
        trial.apply(f.ready(), None).unwrap();
        steps.push(frame("readiness", f, &trial));
    } else {
        let stale = f.bytes(f.child.assignment.attempt.frozen_task);
        assert_eq!(
            deny_report(&mut trial, f.submission(&stale), Some(f.open())),
            Refusal::Stale
        );
        steps.push(frame("stale", f, &trial));
    }
    let version = f.snapshot(&mut trial).task_version().unwrap();
    let request = canonical(&f.request_for(version, &digits)).unwrap();
    trial
        .submit(f.submission(&request), Some(f.open()))
        .unwrap();
    if previous_report.is_none() {
        steps.push(frame("report", f, &trial));
        trial.apply(f.ready(), None).unwrap();
    }
    let read = f.collect(&mut trial);
    assert!(read.snapshot().ready() && read.answer() == Some(&digits));
    steps.push(frame("collection", f, &trial));
    let bytes = f.completion(&read);
    trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    steps.push(frame("result", f, &trial));
    let publication = f.synthesize(&mut trial);
    steps.push(frame("summary", f, &trial));
    f.finish(&mut trial, &publication);
    steps.push(frame("finish", f, &trial));
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    steps.push(frame("exit", f, &trial));
    (steps, request)
}

#[test]
fn desktop_workflow_matches_both_orders_through_observed_exit() {
    let first = Fixture::fresh();
    let second = Fixture::fresh();
    assert!(first.line != second.line);
    let (report_first, submitted) = replay(&first, None);
    let (ready_first, _) = replay(&second, Some(&submitted));
    let observed = json!({ "reportFirst": report_first, "readyFirst": ready_first });
    let preview: Value = serde_json::from_str(include_str!(
        "../../../../../../../docs/validation/fixtures/research-file-workflow.json"
    ))
    .unwrap();
    assert_eq!(observed, preview);
}
