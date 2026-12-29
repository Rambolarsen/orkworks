use super::*;
use portable_pty::ExitStatus;

const STAGED: &[u8] = b"request-1,head-1,effects-1";

fn reserve(runtime: &SessionRuntime) -> Reservation {
    runtime
        .reserve_first_report(&runtime.identity(), STAGED.into())
        .unwrap()
}

#[test]
fn the_decision_is_only_for_the_exact_staged_candidate_and_launch() {
    for change in [
        "none", "empty", "request", "head", "effects", "identity", "owner", "stop", "driver",
    ] {
        let (mut runtime, _rx) = SessionRuntime::live(24, 80);
        runtime.observe_waiter();
        wait_and_deliver(
            Waiter::capture(&runtime),
            || {
                let mut staged = if change == "empty" { &[][..] } else { STAGED };
                let held = runtime
                    .reserve_first_report(&runtime.identity(), staged.into())
                    .unwrap();
                match change {
                    "request" => staged = b"request-2,head-1,effects-1",
                    "head" => staged = b"request-1,head-2,effects-1",
                    "effects" => staged = b"request-1,head-1,effects-2",
                    "identity" => runtime.run_generation += 1,
                    "owner" => {
                        let (mut other, _rx) = SessionRuntime::live(24, 80);
                        other.observe_waiter();
                        runtime.waiter_state = other.waiter_state;
                    }
                    "stop" => runtime.report_revoker(&runtime.identity()).unwrap().close(),
                    "driver" => drop(DriverGuard(runtime.report_revoker(&runtime.identity()))),
                    "none" | "empty" => (),
                    _ => unreachable!(),
                }
                let decision = held.decide(&runtime, staged);
                assert_eq!(decision.is_some(), change == "none", "{change}");
                assert!(runtime
                    .reserve_first_report(&runtime.identity(), STAGED.into())
                    .is_none());
                Ok(ExitStatus::with_exit_code(0))
            },
            |_| (),
        );
    }
}

#[test]
fn exit_after_reservation_closes_delivery_but_preserves_the_exact_decision() {
    let (mut runtime, _rx) = SessionRuntime::live(24, 80);
    runtime.observe_waiter();
    let mut held = None;
    wait_and_deliver(
        Waiter::capture(&runtime),
        || {
            held = Some(reserve(&runtime));
            Ok(ExitStatus::with_exit_code(0))
        },
        |_| (),
    );
    let decision = held.unwrap().decide(&runtime, STAGED).unwrap();
    assert!(decision.delivery_closed(&runtime));
    assert!(!decision.invalidated(&runtime));
}

#[test]
fn a_winning_decision_never_masks_a_failed_wait_or_lost_driver() {
    for failure in [
        "wait",
        "driver",
        "replacement",
        "cancel",
        "stop",
        "stop then failure",
    ] {
        let (mut runtime, _rx) = SessionRuntime::live(24, 80);
        runtime.observe_waiter();
        let mut decision = None;
        wait_and_deliver(
            Waiter::capture(&runtime),
            || {
                let decided = reserve(&runtime).decide(&runtime, STAGED).unwrap();
                assert!(!decided.delivery_closed(&runtime));
                decision = Some(decided);
                match failure {
                    "wait" => return Err("wait failed".into()),
                    "driver" => drop(DriverGuard(runtime.report_revoker(&runtime.identity()))),
                    "replacement" => runtime.runtime_instance_id.push('x'),
                    "cancel" => runtime.report_revoker(&runtime.identity()).unwrap().close(),
                    "stop" | "stop then failure" => {
                        let mut guard = DriverGuard(runtime.report_revoker(&runtime.identity()));
                        guard.close(Termination::Stop);
                        if failure == "stop then failure" {
                            guard.close(Termination::Failure);
                        }
                        guard.0.take();
                    }
                    _ => unreachable!(),
                }
                Ok(ExitStatus::with_exit_code(0))
            },
            |_| (),
        );
        let decision = decision.unwrap();
        assert!(decision.delivery_closed(&runtime), "{failure}");
        assert_eq!(
            decision.invalidated(&runtime),
            !matches!(failure, "cancel" | "stop"),
            "{failure}"
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Veto {
    Stop,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    BeforeDecision,
    AfterDecision,
    AfterCommit,
}

#[test]
fn explicit_stop_orders_with_the_sqlite_decision() {
    check_orders(Veto::Stop);
}

#[test]
fn cancellation_orders_with_the_sqlite_decision() {
    check_orders(Veto::Cancel);
}

fn check_orders(veto: Veto) {
    for timing in [
        Timing::BeforeDecision,
        Timing::AfterDecision,
        Timing::AfterCommit,
    ] {
        let state = super::super::tests::test_state_with_runtime_session("child");
        let (mut runtime, _rx) = SessionRuntime::live(24, 80);
        runtime.observe_waiter();
        let waiter = Waiter::capture(&runtime);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("child")
            .unwrap()
            .runtime = runtime;
        wait_and_deliver(
            waiter,
            || {
                let held = reserve(&state.sessions.lock().unwrap()["child"].runtime);
                let decision = commit_witness(&state, held, veto, timing);
                let sessions = state.sessions.lock().unwrap();
                let handle = &sessions["child"];
                assert_eq!(*handle.kill_tx.borrow(), veto == Veto::Stop);
                let runtime = &handle.runtime;
                assert!(runtime
                    .reserve_first_report(&runtime.identity(), STAGED.into())
                    .is_none());
                assert_eq!(
                    decision.is_none(),
                    timing == Timing::BeforeDecision,
                    "{timing:?}"
                );
                if let Some(decided) = decision {
                    assert!(decided.delivery_closed(runtime));
                    assert!(!decided.invalidated(runtime));
                }
                Ok(ExitStatus::with_exit_code(0))
            },
            |_| (),
        );
    }
}

// One synthetic row makes commit and rollback distinguishable on reopen.
fn commit_witness(
    state: &Arc<crate::AppState>,
    held: Reservation,
    veto: Veto,
    timing: Timing,
) -> Option<CommitDecision> {
    use super::super::CapturedRuntimeStop;
    use rusqlite::{Connection, OpenFlags};
    use std::{sync::mpsc, time::Duration};

    const TIMEOUT: Duration = Duration::from_secs(10);
    let (stop, cancel) = {
        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions["child"];
        let stop = CapturedRuntimeStop::capture(handle);
        let cancel = handle.runtime.report_revoker(&stop.identity).unwrap();
        (stop, cancel)
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("witness.sqlite");
    let mut db = Connection::open(&path).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=DELETE; PRAGMA synchronous=EXTRA;
         CREATE TABLE witness (payload BLOB NOT NULL); BEGIN IMMEDIATE;",
    )
    .unwrap();
    db.execute("INSERT INTO witness VALUES (?1)", [STAGED])
        .unwrap();
    let staged: Vec<u8> = db
        .query_row("SELECT payload FROM witness", [], |r| r.get(0))
        .unwrap();

    let (pause, paused) = mpsc::channel();
    let (resume, resumed) = mpsc::channel();
    let (record, recorded) = mpsc::channel();
    let owner = Arc::clone(state);
    let in_hook = pause.clone();
    let mut pending = Some(held);
    db.commit_hook(Some(move || {
        // SQLite rolls back on true. Never panic across the callback or
        // wait for the veto while holding the session registry lock.
        let stall = || in_hook.send(()).is_ok() && resumed.recv_timeout(TIMEOUT).is_ok();
        if timing == Timing::BeforeDecision && !stall() {
            return true;
        }
        let decision = pending.take().and_then(|held| {
            let sessions = owner.sessions.try_lock().ok()?;
            held.decide(&sessions.get("child")?.runtime, &staged)
        });
        let rejected = decision.is_none();
        record.send(decision).is_err() || rejected || (timing == Timing::AfterDecision && !stall())
    }))
    .unwrap();

    let commit = std::thread::scope(|scope| {
        scope.spawn(move || {
            paused.recv_timeout(TIMEOUT).unwrap();
            // Check the recorded order from the revoker's side too. A
            // successful snapshot alone would leave no decision here.
            let decided = cancel.0.load(Ordering::Acquire) & DECIDED != 0;
            assert_eq!(decided, timing != Timing::BeforeDecision);
            match veto {
                Veto::Stop => {
                    stop.close();
                    stop.signal(state, "child").unwrap();
                }
                Veto::Cancel => cancel.close(),
            }
            assert!(cancel.revoked());
            resume.send(()).unwrap();
        });
        let result = db.execute_batch("COMMIT");
        if timing == Timing::AfterCommit {
            pause.send(()).unwrap();
        }
        result
    });
    if timing == Timing::BeforeDecision {
        assert_eq!(
            commit.unwrap_err().sqlite_extended_error_code(),
            Some(rusqlite::ffi::SQLITE_CONSTRAINT_COMMITHOOK)
        );
    } else {
        commit.unwrap();
    }
    drop(db);
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let rows = db
        .prepare("SELECT payload FROM witness")
        .unwrap()
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let expected = if timing == Timing::BeforeDecision {
        vec![]
    } else {
        vec![STAGED]
    };
    assert_eq!(rows, expected, "{veto:?} {timing:?}");
    recorded.try_recv().unwrap()
}
