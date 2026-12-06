//! A fresh unqualified recovery lifetime after explicit retirement.
//! Repaired or ambiguous storage is never a StartingDomain or a feedback
//! certificate. There is no production recovery/adoption caller yet.
use super::*;

pub(in crate::workflow_observations) struct RecoveryDomain {
    domain: BoundDomain,
    state: Mutex<RecoveryState>,
}

enum RecoveryState {
    Pending,
    Unavailable,
    Recovered(StoreInner),
}

impl StartingDomain {
    pub(in crate::workflow_observations) fn reserve_recovery(
        &self,
        deadline: Instant,
    ) -> io::Result<RecoveryDomain> {
        RecoveryDomain::reserve_from_retired(&self.domain, deadline)
    }
}

impl RecoveryDomain {
    fn reserve_from_retired(domain: &BoundDomain, deadline: Instant) -> io::Result<Self> {
        Ok(Self {
            domain: domain.replace_for_recovery(bounded_deadline(deadline))?,
            state: Mutex::new(RecoveryState::Pending),
        })
    }

    /// One attempt, one original admission and inner guard. Failure never
    /// publishes a partial cache or returns this generation to Pending.
    pub(in crate::workflow_observations) fn recover(&self, deadline: Instant) -> io::Result<()> {
        let deadline = bounded_deadline(deadline);
        let admission = self.domain.admit()?;
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        if !matches!(*state, RecoveryState::Pending) {
            return Err(unavailable());
        }
        *state = RecoveryState::Unavailable;
        let candidate = admission.recover_ordinary(Utc::now(), deadline)?;
        *state = RecoveryState::Recovered(candidate);
        Ok(())
    }

    pub(in crate::workflow_observations) fn try_retire(&self) -> io::Result<()> {
        self.domain.try_retire()?;
        *self.state.lock().map_err(|_| unavailable())? = RecoveryState::Unavailable;
        Ok(())
    }

    /// A recovery retry requires explicit idle retirement and a new
    /// unqualified token, never resurrection or a strict starting proof.
    pub(in crate::workflow_observations) fn reserve_replacement(
        &self,
        deadline: Instant,
    ) -> io::Result<Self> {
        Self::reserve_from_retired(&self.domain, deadline)
    }
}

#[cfg(test)]
mod tests;
