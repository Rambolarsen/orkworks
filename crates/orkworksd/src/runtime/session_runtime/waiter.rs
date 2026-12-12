//! A successful wait establishes exit, never its cause or permission to publish.
use super::{ChildExitResult, SessionRuntime};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

const ARMED: u8 = 0;
const WAITING: u8 = 1;
const EXITED: u8 = 2;
const UNAVAILABLE: u8 = 3;

#[derive(Debug)]
pub(super) struct Waiter(Arc<AtomicU8>);

impl Waiter {
    // Only one startup can own this launch's observation. Capture before
    // constructing the future so even dropping it unpolled closes the slot.
    pub(super) fn capture(runtime: &SessionRuntime) -> Option<Self> {
        let state = runtime.waiter_state.as_ref()?;
        state
            .compare_exchange(ARMED, WAITING, Ordering::Relaxed, Ordering::Relaxed)
            .ok()?;
        Some(Self(state.clone()))
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        // The guard is the only writer after capture.
        let _ = self
            .0
            .compare_exchange(WAITING, UNAVAILABLE, Ordering::Release, Ordering::Relaxed);
    }
}

pub(super) fn wait_and_deliver(
    waiter: Option<Waiter>,
    wait: impl FnOnce() -> ChildExitResult,
    deliver: impl FnOnce(ChildExitResult),
) {
    let result = wait();
    if let Some(guard) = waiter {
        guard.0.store(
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
        match self.waiter_state.as_ref()?.load(Ordering::Acquire) {
            WAITING => Some(false),
            EXITED => Some(true),
            _ => None,
        }
    }
}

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
                        if actual.is_ok() { EXITED } else { UNAVAILABLE }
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
        assert_eq!(state.load(Ordering::Acquire), UNAVAILABLE);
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
        assert_eq!(state.load(Ordering::Acquire), UNAVAILABLE);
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
}
