//! Source-only ordinary starting proof and bound accepted writes for ADR 0130.
//!
//! A reserved bound generation owns at most one strictly reconstructed
//! StoreInner. Neither a pending reservation nor a failed proof is usable.
//! Blocking I/O and inner locking belong outside application guards. Raw
//! inventory never escapes the admission and no production writer, adoption,
//! recovery path, snapshot publication or receipt is wired to this seam.
use super::registry::BoundDomain;
use super::*;
use crate::workspace_runtime::WorkspaceLease;
use std::time::Instant;

pub(in crate::workflow_observations) struct StartingDomain {
    domain: BoundDomain,
    state: Mutex<StartingState>,
}

enum StartingState {
    Pending,
    /// Terminal for this lifetime. No retained candidate is published.
    Unavailable,
    Qualified(StoreInner),
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "ordinary observation continuity unavailable",
    )
}

fn bounded_deadline(deadline: Instant) -> Instant {
    deadline.min(Instant::now() + crate::workflow_observations::OPERATION_BOUND)
}

fn qualified_state(
    counter: u64,
    idempotency: HashMap<(String, String), IdempotencyEntry>,
    session_cache: HashMap<String, SessionCache>,
) -> StartingState {
    StartingState::Qualified(StoreInner {
        permits: HashMap::new(),
        #[cfg(test)]
        capture_gate: None,
        last_issued_sequence: counter,
        degraded: false,
        idempotency,
        diagnostics: HashMap::new(),
        session_cache,
        #[cfg(test)]
        clock_override: None,
    })
}

impl StartingDomain {
    /// Inert marker/physical preflight before reserving; no creation or
    /// recovery. Reservation is not a successful starting proof.
    pub(in crate::workflow_observations) fn reserve(
        root: &Path,
        lease: Arc<WorkspaceLease>,
    ) -> io::Result<Self> {
        let deadline = Instant::now() + crate::workflow_observations::OPERATION_BOUND;
        let io = ordinary_io::OrdinaryIo::open(root, lease)?;
        io.reject_sql_markers(deadline)?;
        let domain = BoundDomain::reserve(io)?;
        Ok(Self {
            domain,
            state: Mutex::new(StartingState::Pending),
        })
    }

    /// Exclusive new lifetime, not reconstruction or recovery. No cache is
    /// shared or published until the original admitted initialization settles.
    pub(in crate::workflow_observations) fn create_new(
        root: &Path,
        lease: Arc<WorkspaceLease>,
        deadline: Instant,
    ) -> io::Result<Self> {
        let domain = BoundDomain::create_new(root, lease, bounded_deadline(deadline))?;
        Ok(Self {
            domain,
            state: Mutex::new(qualified_state(0, HashMap::new(), HashMap::new())),
        })
    }

    /// Attempt exactly once under original admission and the unique inner
    /// synchronization. Every fallible step after pending-to-unavailable
    /// leaves the lifetime unavailable, with no partial cache.
    pub(in crate::workflow_observations) fn establish(&self, deadline: Instant) -> io::Result<()> {
        let deadline = bounded_deadline(deadline);
        let admission = self.domain.admit()?;
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        if !matches!(*state, StartingState::Pending) {
            return Err(unavailable());
        }
        *state = StartingState::Unavailable;
        let now = Utc::now();
        let candidate = admission.reconstruct_starting(now, deadline)?;
        admission.verify_counter(candidate.counter, deadline)?;
        *state = qualified_state(
            candidate.counter,
            candidate.idempotency,
            candidate.session_cache,
        );
        Ok(())
    }

    /// Coherent current issued counter, not a receipt or history read.
    /// Uncertainty permanently invalidates the qualified candidate before
    /// releasing the inner guard and original admission.
    pub(in crate::workflow_observations) fn current_counter(
        &self,
        deadline: Instant,
    ) -> io::Result<u64> {
        let deadline = bounded_deadline(deadline);
        let admission = self.domain.admit()?;
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        let StartingState::Qualified(inner) = &*state else {
            return Err(unavailable());
        };
        let expected = inner.last_issued_sequence;
        if let Err(error) = admission.verify_counter(expected, deadline) {
            *state = StartingState::Unavailable;
            return Err(error);
        }
        Ok(expected)
    }

    /// A busy retirement does not disturb the currently qualified state.
    /// Successful retirement excludes all admissions before invalidating.
    pub(in crate::workflow_observations) fn try_retire(&self) -> io::Result<()> {
        self.domain.try_retire()?;
        *self.state.lock().map_err(|_| unavailable())? = StartingState::Unavailable;
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static AFTER_RECONSTRUCTION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(super) fn after_reconstruction() {
    AFTER_RECONSTRUCTION.with(|hook| {
        if let Some(callback) = hook.borrow_mut().take() {
            callback();
        }
    });
}

#[cfg(test)]
mod tests;

mod write;
#[cfg(test)]
use write::{AFTER_RECORD_COUNTER, AFTER_RECORD_SEGMENT};

#[cfg(test)]
mod new_store_tests;

#[cfg(test)]
mod maintenance_tests;

mod maintenance;
#[cfg(test)]
use maintenance::{AFTER_MAINTENANCE_EFFECT, AFTER_MAINTENANCE_PREPARE};

mod recovery;
