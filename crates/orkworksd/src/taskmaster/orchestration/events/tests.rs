use super::super::tests::after;
use super::*;

fn wait(run: &mut ResearchRun, from: &Cursor) -> Result<Reply, Refusal> {
    let current = run.state.binding;
    run.parent_events(&current, current.parent)
        .wait(from, Duration::ZERO, 0)
}

// One normal research attempt has fewer transitions than the ring can hold.
// Drive the retention boundary directly, without adding a launch or retry.
#[test]
fn an_overwritten_cursor_requires_a_read_instead_of_partial_history() {
    let mut run = after(11);
    let binding = run.state.binding;
    let snapshot = |run: &mut ResearchRun| {
        run.parent_events(&binding, binding.parent)
            .snapshot()
            .unwrap()
    };
    let old = snapshot(&mut run);
    let advance = |run: &mut ResearchRun| {
        let version = run.state.advance(Change::Run).unwrap().versions.run;
        run.state
            .events
            .record(version, Action::Ready, &binding.plan)
            .unwrap();
    };
    for _ in 0..256 {
        advance(&mut run);
    }
    let Reply::Changed(hints) = wait(&mut run, old.cursor()).unwrap() else {
        panic!("expected full ring")
    };
    assert_eq!(hints.len(), 256);
    assert_eq!(hints.first().unwrap().cursor, 12);
    assert_eq!(hints.last().unwrap().cursor, 267);
    advance(&mut run);
    assert_eq!(run.state.events.hints.len(), 256);
    assert!(matches!(
        wait(&mut run, old.cursor()),
        Ok(Reply::RefreshRequired { run: 269 })
    ));
    assert!(!old.current(&run.state));
    let refreshed = snapshot(&mut run);
    assert!(refreshed.current(&run.state));
    assert_eq!(refreshed.report(), old.report());
    assert!(matches!(
        wait(&mut run, refreshed.cursor()),
        Ok(Reply::NoChange)
    ));
    advance(&mut run);
    let Reply::Changed(hints) = wait(&mut run, refreshed.cursor()).unwrap() else {
        panic!("expected next event")
    };
    assert_eq!(
        hints,
        [Hint {
            cursor: 269,
            run: 270,
            notice: Notice::Ready(binding.plan.task)
        }]
    );
}

#[test]
fn mismatched_counters_and_cursor_exhaustion_leave_the_run_readable() {
    let mut run = after(9);
    let binding = run.state.binding;
    let read = run
        .parent_events(&binding, binding.parent)
        .snapshot()
        .unwrap();
    let mut future = read.cursor().clone();
    future.index += 1;
    assert_eq!(wait(&mut run, &future).unwrap_err(), Refusal::Stale);
    let mut mismatched = read.cursor().clone();
    mismatched.versions.run -= 1;
    assert_eq!(wait(&mut run, &mismatched).unwrap_err(), Refusal::Stale);
    let child = read.child().unwrap();
    run.state.events.cursor = i32::MAX as u32;
    let before = run.state.clone();
    let ready = Event {
        current: &binding,
        evidence: Evidence::CodexStop(child),
        action: Action::Ready,
        startup: None,
    };
    assert_eq!(run.apply(ready), Err(Refusal::Exhausted));
    assert_eq!(run.state, before);
    let latest = run
        .parent_events(&binding, binding.parent)
        .snapshot()
        .unwrap();
    assert!(!latest.ready());
    assert_eq!(latest.cursor().index, i32::MAX as u32);
    assert!(latest.current(&run.state));
    assert_eq!(
        run.parent_events(&binding, binding.parent)
            .wait(latest.cursor(), Duration::ZERO, 30)
            .unwrap_err(),
        Refusal::Exhausted
    );

    // The last possible run change is still observable and replayable.
    // Once collected, no new wait can ever be satisfied.
    let mut run = after(9);
    run.state.versions.run = i32::MAX as u32 - 1;
    run.state.events.cursor = i32::MAX as u32 - 2;
    let before = run
        .parent_events(&binding, binding.parent)
        .snapshot()
        .unwrap();
    let last = run.apply(ready).unwrap();
    assert_eq!(last.versions.run, i32::MAX as u32);
    let Reply::Changed(hints) = wait(&mut run, before.cursor()).unwrap() else {
        panic!("missing final event")
    };
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].run, last.versions.run);
    let latest = run
        .parent_events(&binding, binding.parent)
        .snapshot()
        .unwrap();
    assert!(latest.ready());
    assert_eq!(latest.decision(), last);
    assert_eq!(run.apply(ready), Ok(last));
    assert_eq!(
        run.parent_events(&binding, binding.parent)
            .wait(latest.cursor(), Duration::ZERO, 30)
            .unwrap_err(),
        Refusal::Exhausted
    );
}
