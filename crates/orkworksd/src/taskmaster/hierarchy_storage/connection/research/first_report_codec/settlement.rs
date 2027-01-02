//! Match the original writer's result to a fresh read on that connection.
//! This is private evidence for one local collection. It grants no replay
//! or delivery rights. Only the disposable fixture can supply a writer.
use super::{Binding, Budget, CheckedSubmission, ControlInputs, Publication};
use rusqlite::{Connection, Transaction, TransactionBehavior, TransactionState, DEFAULT_NAME};

enum Disposition {
    Committed,
    RolledBack,
}

pub(in super::super::super) enum Observation {
    Retained(Binding),
    Prior,
}

// The independent reference at H and the owner stay paired with the
// original candidate. Neither connection holds a transaction between reads.
pub(in super::super::super) struct SettledAttempt<'db, 'a> {
    owner: &'db mut Connection,
    reference: &'db mut Connection,
    original: CheckedSubmission<'a>,
    disposition: Disposition,
}

fn idle(db: &Connection) -> Option<()> {
    (db.is_autocommit()
        && !db.is_busy()
        && db.transaction_state(DEFAULT_NAME).ok()? == TransactionState::None)
        .then_some(())
}

impl SettledAttempt<'_, '_> {
    // Failure on either path leaves the evidence unavailable. In particular,
    // an absent acceptance never selects the prior-state comparison.
    pub(in super::super::super) fn read(
        &mut self,
        proposal: &Publication<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<Observation> {
        idle(self.reference)?;
        idle(self.owner)?;
        let before = Transaction::new(self.reference, TransactionBehavior::Deferred).ok()?;
        let current = Transaction::new(self.owner, TransactionBehavior::Deferred).ok()?;
        let result = match self.disposition {
            Disposition::Committed => proposal
                .verify_retained_submission(&before, &current, local, &self.original, budget)
                .map(Observation::Retained),
            Disposition::RolledBack => proposal
                .verify_unchanged_submission(&before, &current, local, &self.original, budget)
                .map(|()| Observation::Prior),
        };
        current.rollback().ok()?;
        before.rollback().ok()?;
        idle(self.owner)?;
        idle(self.reference)?;
        result
    }
}

#[cfg(test)]
pub(in super::super::super) enum Finish {
    Commit,
    Rollback,
}

#[cfg(test)]
impl<'db, 'a> SettledAttempt<'db, 'a> {
    // The fixture requests an operation, never supplies its result. The
    // writer must see exactly H before the first edit. Its own view can
    // validate a staged successor but cannot be used for the later read.
    pub(in super::super::super) fn in_memory(
        owner: &'db mut Connection,
        reference: &'db mut Connection,
        proposal: &Publication<'a>,
        local: &ControlInputs<'a>,
        child: super::Submission<'_>,
        stage: impl FnOnce(&Connection) -> Finish,
        budget: &mut Budget,
    ) -> Option<Self> {
        for db in [&*owner, &*reference] {
            idle(db)?;
            if !db.path()?.is_empty() {
                return None;
            }
        }
        let before = Transaction::new(reference, TransactionBehavior::Deferred).ok()?;
        let mut writer = Transaction::new(owner, TransactionBehavior::Immediate).ok()?;
        super::isolated(&writer, budget)?;
        let original = proposal.capture_submission(&before, local, child, budget)?;
        super::read_view(&before, budget)?;
        super::physical::stored::unchanged(&before, &writer, original.before, local, budget)?;

        // Ending the outer transaction during fixture setup discards this
        // savepoint, even if setup has already started another transaction.
        let changes = writer.savepoint().ok()?;
        let finish = stage(&changes);
        changes.commit().ok()?;
        if writer.is_autocommit()
            || writer.transaction_state(DEFAULT_NAME).ok()? != TransactionState::Write
        {
            return None;
        }
        let disposition = match finish {
            Finish::Commit => {
                proposal.check_successor(&before, &writer, local, budget)?;
                writer.commit().ok()?;
                Disposition::Committed
            }
            Finish::Rollback => {
                writer.rollback().ok()?;
                Disposition::RolledBack
            }
        };
        before.rollback().ok()?;
        idle(owner)?;
        idle(reference)?;
        Some(Self {
            owner,
            reference,
            original,
            disposition,
        })
    }

    pub(in super::super::super) fn fixture_owner(&self) -> &Connection {
        self.owner
    }
}
