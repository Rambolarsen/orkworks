//! A successful wait establishes exit, never its cause or permission to publish.
use super::{ChildExitResult, SessionRuntime};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

#[cfg(test)]
const ARMED: u8 = 0;
const WAITING: u8 = 1;
const EXITED: u8 = 2;
const UNAVAILABLE: u8 = 4;
const ACTIVE: u8 = 8;
const RESERVED: u8 = 16;
const REVOKED: u8 = 32;
const DECIDED: u8 = 64;
const DRIVER_FAILED: u8 = 128;

// All changes set bits monotonically in one launch-local modification order.
// Capturing startup alone does not mean a waiter has actually started.
const OPEN: u8 = WAITING | ACTIVE;

pub(super) struct ReportRevoker(Arc<AtomicU8>);

impl ReportRevoker {
    #[cfg(test)]
    pub(super) fn revoked(&self) -> bool {
        self.0.load(Ordering::Acquire) & REVOKED != 0
    }
    pub(super) fn close(&self) {
        self.0.fetch_or(REVOKED, Ordering::AcqRel);
    }
}

pub(super) enum Termination {
    Stop,
    Failure,
}

// Construct before spawning so losing the driver even before polling
// vetoes a candidate. Disarm only after exact runtime finalization.
pub(super) struct DriverGuard(pub(super) Option<ReportRevoker>);

impl DriverGuard {
    pub(super) fn close(&self, cause: Termination) {
        let Some(owner) = &self.0 else { return };
        match cause {
            Termination::Stop => owner.close(),
            Termination::Failure => {
                // Driver loss stays a strict veto even if a stop came first.
                owner.0.fetch_or(REVOKED | DRIVER_FAILED, Ordering::AcqRel);
            }
        }
    }
}

impl Drop for DriverGuard {
    fn drop(&mut self) {
        self.close(Termination::Failure);
    }
}

// Only fixtures supply prepared bytes until authenticated submission exists.
// No clone, rearm on drop, candidate replacement or storage operation.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Reservation {
    identity: super::RuntimeIdentity,
    launch: Arc<AtomicU8>,
    candidate: Box<[u8]>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Reservation {
    fn original_launch(&self, current: &SessionRuntime) -> bool {
        current.matches_identity(&self.identity)
            && current
                .waiter_state
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &self.launch))
    }

    // A snapshot is useful to tests but must never authorize a commit.
    #[cfg(test)]
    fn vetoed(&self, current: &SessionRuntime) -> bool {
        !self.original_launch(current)
            || self.launch.load(Ordering::Acquire) & (REVOKED | UNAVAILABLE) != 0
    }

    // Only the transaction owner can supply the complete staged candidate.
    // Consume the reservation even if the owner or bytes no longer match.
    pub(super) fn decide(self, current: &SessionRuntime, staged: &[u8]) -> Option<CommitDecision> {
        if staged.is_empty() || self.candidate.as_ref() != staged || !self.original_launch(current)
        {
            return None;
        }
        // One order with both stop and cancellation. A successful wait
        // after reservation is the only intervening change we accept.
        self.launch
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state & !EXITED == (OPEN | RESERVED)).then_some(state | DECIDED)
            })
            .ok()?;
        Some(CommitDecision(self))
    }
}

// This records only the stop/cancel order, never persistence or a right
// to retry. The storage owner must enforce all independent fences.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct CommitDecision(Reservation);

#[cfg_attr(not(test), allow(dead_code))]
impl CommitDecision {
    pub(super) fn invalidated(&self, current: &SessionRuntime) -> bool {
        !self.0.original_launch(current)
            || self.0.launch.load(Ordering::Acquire) & (UNAVAILABLE | DRIVER_FAILED) != 0
    }

    pub(super) fn delivery_closed(&self, current: &SessionRuntime) -> bool {
        !self.0.original_launch(current)
            || current.commands_closed()
            || self.0.launch.load(Ordering::Acquire) & (REVOKED | UNAVAILABLE | EXITED) != 0
    }
}

impl SessionRuntime {
    pub(super) fn report_revoker(
        &self,
        expected: &super::RuntimeIdentity,
    ) -> Option<ReportRevoker> {
        if !self.matches_identity(expected) {
            return None;
        }
        Some(ReportRevoker(self.waiter_state.clone()?))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn reserve_first_report(
        &self,
        expected: &super::RuntimeIdentity,
        candidate: Box<[u8]>,
    ) -> Option<Reservation> {
        if !self.matches_identity(expected) || self.commands_closed() {
            return None;
        }
        let launch = self.waiter_state.as_ref()?;
        launch
            .compare_exchange(OPEN, OPEN | RESERVED, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Reservation {
            identity: expected.clone(),
            launch: launch.clone(),
            candidate,
        })
    }
}

#[derive(Debug)]
pub(super) struct Waiter(Arc<AtomicU8>);

impl Waiter {
    pub(super) fn revoker(&self) -> ReportRevoker {
        ReportRevoker(self.0.clone())
    }
    // Only one startup can own this launch's observation. Capture before
    // constructing the future so even dropping it unpolled closes the slot.
    pub(super) fn capture(runtime: &SessionRuntime) -> Option<Self> {
        let state = runtime.waiter_state.as_ref()?;
        // Even a pre-start cancellation must still record the wait result.
        if state.fetch_or(WAITING, Ordering::AcqRel) & WAITING != 0 {
            return None;
        }
        Some(Self(state.clone()))
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        // Only the waiter sets EXITED. Never erase a concurrent veto.
        let _ = self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |s| {
                (s & EXITED == 0).then_some(s | UNAVAILABLE)
            });
    }
}

pub(super) fn wait_and_deliver(
    waiter: Option<Waiter>,
    wait: impl FnOnce() -> ChildExitResult,
    deliver: impl FnOnce(ChildExitResult),
) {
    if let Some(guard) = &waiter {
        guard.0.fetch_or(ACTIVE, Ordering::AcqRel);
    }
    let result = wait();
    if let Some(guard) = waiter {
        guard.0.fetch_or(
            if result.is_ok() { EXITED } else { UNAVAILABLE },
            Ordering::Release,
        );
    }
    deliver(result);
}

#[cfg(test)]
impl SessionRuntime {
    pub(super) fn observe_waiter(&mut self) {
        assert!(!self.commands_closed() && !self.startup_spawned() && self.waiter_state.is_none());
        self.waiter_state = Some(Arc::new(AtomicU8::new(ARMED)));
    }

    pub(super) fn waiter_exited(&self, expected: &super::RuntimeIdentity) -> Option<bool> {
        if !self.matches_identity(expected) {
            return None;
        }
        let s = self.waiter_state.as_ref()?.load(Ordering::Acquire);
        (s & WAITING != 0 && s & UNAVAILABLE == 0).then_some(s & EXITED != 0)
    }
}

#[cfg(test)]
mod cutoff_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::ExitStatus;

    #[test]
    fn waiter_records_result_before_delivery() {
        for result in [
            Ok(ExitStatus::with_exit_code(0)),
            Ok(ExitStatus::with_exit_code(7)),
            Err("wait failed".to_owned()),
        ] {
            let expected = result.as_ref().map(|s| s.exit_code()).map_err(Clone::clone);
            let mut delivered = false;
            let state = Arc::new(AtomicU8::new(WAITING));
            wait_and_deliver(
                Some(Waiter(state.clone())),
                || result,
                |actual| {
                    assert_eq!(
                        actual.as_ref().map(|s| s.exit_code()).map_err(Clone::clone),
                        expected
                    );
                    assert_eq!(
                        state.load(Ordering::Acquire),
                        OPEN | if actual.is_ok() { EXITED } else { UNAVAILABLE }
                    );
                    delivered = true;
                },
            );
            assert!(delivered);
        }
    }

    #[test]
    fn waiter_lost_before_start_or_during_wait_is_unavailable() {
        let state = Arc::new(AtomicU8::new(WAITING));
        let guard = Waiter(state.clone());
        let (tx, mut rx) = super::super::make_child_exit_channel();
        let task = move || {
            wait_and_deliver(
                Some(guard),
                || unreachable!(),
                |result| {
                    let _ = tx.send(result);
                },
            )
        };
        drop(task);
        assert_ne!(state.load(Ordering::Acquire) & UNAVAILABLE, 0);
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        ));

        let state = Arc::new(AtomicU8::new(WAITING));
        let guard = Waiter(state.clone());
        let result = std::panic::catch_unwind(move || {
            wait_and_deliver(Some(guard), || panic!("wait failed"), |_| unreachable!());
        });
        assert!(result.is_err());
        assert_ne!(state.load(Ordering::Acquire) & UNAVAILABLE, 0);
    }

    #[test]
    fn waiter_completion_is_bound_to_one_runtime_even_if_receiver_disappears() {
        let (mut original, _control) = SessionRuntime::live(24, 80);
        let identity = original.identity();
        assert!(Waiter::capture(&original).is_none());
        assert_eq!(original.waiter_exited(&identity), None);
        original.observe_waiter();
        let guard = Waiter::capture(&original).unwrap();
        assert!(Waiter::capture(&original).is_none());
        assert_eq!(original.waiter_exited(&identity), Some(false));
        let (mut replacement, _control2) = SessionRuntime::live(24, 80);
        replacement.observe_waiter();
        let _current = Waiter::capture(&replacement).unwrap();
        let (tx, rx) = super::super::make_child_exit_channel();
        drop(rx);
        wait_and_deliver(
            Some(guard),
            || Ok(ExitStatus::with_exit_code(0)),
            |result| {
                assert!(tx.send(result).is_err());
            },
        );
        assert_eq!(original.waiter_exited(&identity), Some(true));
        assert!(Waiter::capture(&original).is_none());
        assert_eq!(replacement.waiter_exited(&identity), None);
        assert_eq!(
            replacement.waiter_exited(&replacement.identity()),
            Some(false)
        );
        assert!(Waiter::capture(&SessionRuntime::detached_test()).is_none());
    }

    #[test]
    fn only_one_exact_candidate_can_precede_exit() {
        let (mut runtime, _rx) = SessionRuntime::live(24, 80);
        let id = runtime.identity();
        let claim = |r: &SessionRuntime, byte| r.reserve_first_report(&id, Box::new([byte]));
        assert!(claim(&runtime, 0).is_none());
        runtime.observe_waiter();
        let guard = Waiter::capture(&runtime);
        assert!(claim(&runtime, 0).is_none());
        let mut winner = None;
        wait_and_deliver(
            guard,
            || {
                let mut stale = id.clone();
                stale.runtime_instance_id.push('x');
                assert!(runtime
                    .reserve_first_report(&stale, Box::new([0]))
                    .is_none());
                let contenders = std::thread::scope(|scope| {
                    let a = scope.spawn(|| claim(&runtime, 1));
                    let b = claim(&runtime, 2);
                    [a.join().unwrap(), b]
                });
                assert_eq!(contenders.iter().flatten().count(), 1);
                for (i, held) in contenders.into_iter().enumerate() {
                    if let Some(held) = held {
                        assert_eq!(&*held.candidate, &[i as u8 + 1]);
                        winner = Some(held);
                    }
                }
                Ok(ExitStatus::with_exit_code(0))
            },
            |_| assert!(claim(&runtime, 3).is_none()),
        );
        let held = winner.unwrap();
        assert!(!held.vetoed(&runtime));
        let (mut replacement, _rx2) = SessionRuntime::live(24, 80);
        replacement.observe_waiter();
        assert!(held.vetoed(&replacement));
        assert!(replacement.report_revoker(&id).is_none());
        let stale = runtime.report_revoker(&id).unwrap();
        wait_and_deliver(
            Waiter::capture(&replacement),
            || {
                stale.close();
                let current = replacement
                    .reserve_first_report(&replacement.identity(), Box::new([4]))
                    .unwrap();
                stale.close();
                assert!(!current.vetoed(&replacement));
                Ok(ExitStatus::with_exit_code(0))
            },
            |_| (),
        );
        assert!(held.vetoed(&runtime));
        assert_eq!(runtime.waiter_exited(&id), Some(true));
    }

    #[test]
    fn lost_claim_wait_failure_and_cancellation_never_reopen() {
        for mode in [
            "lost driver",
            "lost claim",
            "failed wait",
            "lost waiter",
            "cancel",
            "exit first",
            "cancel first",
        ] {
            let (mut runtime, _rx) = SessionRuntime::live(24, 80);
            runtime.observe_waiter();
            let id = runtime.identity();
            let claim = || runtime.reserve_first_report(&id, Box::new([1]));
            let revoke = runtime.report_revoker(&id).unwrap();
            let mut held = None;
            if mode == "cancel first" {
                revoke.close();
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                wait_and_deliver(
                    Waiter::capture(&runtime),
                    || {
                        if mode == "cancel first" {
                            assert!(claim().is_none());
                        } else if mode != "exit first" {
                            held = Some(claim().unwrap());
                        }
                        match mode {
                            "lost claim" => drop(held.take()),
                            "lost driver" => drop(DriverGuard(runtime.report_revoker(&id))),
                            "failed wait" => return Err("failed".into()),
                            "lost waiter" => panic!("lost waiter"),
                            "cancel" => revoke.close(),
                            _ => (),
                        }
                        if mode != "exit first" {
                            assert!(claim().is_none());
                        }
                        Ok(ExitStatus::with_exit_code(0))
                    },
                    |_| (),
                );
            }));
            assert_eq!(result.is_err(), mode == "lost waiter");
            assert!(claim().is_none());
            if let Some(held) = held {
                assert!(held.vetoed(&runtime));
            }
            assert_eq!(
                runtime.waiter_exited(&id),
                (!matches!(mode, "failed wait" | "lost waiter")).then_some(true)
            );
        }
    }

    #[test]
    fn exact_stop_vetoes_before_or_after_wait_but_cleanup_does_not() {
        for early in [true, false] {
            let state = super::super::tests::test_state_with_runtime_session("stop");
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("stop").unwrap();
            let stale = super::super::CapturedRuntimeStop::capture(handle);
            let (runtime, _rx) = SessionRuntime::live(24, 80);
            handle.runtime = runtime;
            handle.runtime.observe_waiter();
            let runtime = &handle.runtime;
            let stop = super::super::CapturedRuntimeStop::capture(handle);
            let mut held = None;
            wait_and_deliver(
                Waiter::capture(runtime),
                || {
                    held = runtime.reserve_first_report(&runtime.identity(), Box::new([5]));
                    assert!(stale.signal_current(handle).is_err());
                    stop.close();
                    assert!(!held.as_ref().unwrap().vetoed(runtime));
                    if early {
                        stop.signal_current(handle).unwrap();
                    }
                    Ok(ExitStatus::with_exit_code(0))
                },
                |_| (),
            );
            let held = held.unwrap();
            assert_eq!(held.vetoed(runtime), early);
            if !early {
                stop.signal_current(handle).unwrap();
            }
            assert!(*handle.kill_tx.borrow());
            assert!(held.vetoed(runtime));
        }
    }
}
