//! Source-only existing-counter mutation for ADR 0130. The future caller
//! must retain original admission and inner synchronization across the
//! reservation and accepted-record effect. Every error is uncertain for
//! continuity, not a rollback guarantee or permission to retry stale state.
use super::*;
use std::time::Instant;

fn check(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "ordinary counter reservation expired",
        ));
    }
    Ok(())
}

impl OrdinaryIo {
    /// Reserve exactly one additional issued slot on the pinned directory.
    /// Zero still requires exclusive initialization proof; an exhausted
    /// counter cannot advance or qualify. This method grants no authority.
    pub(in crate::workflow_observations) fn reserve_counter(
        &self,
        expected: u64,
        deadline: Instant,
    ) -> io::Result<u64> {
        self.reserve_counter_inner(expected, None, deadline)
    }

    /// Only an exclusive new-store generation can supply the original
    /// definitive zero proof. The ordinary existing-counter API still refuses zero.
    pub(in crate::workflow_observations) fn reserve_first_counter(
        &self,
        proof: ZeroProof,
        deadline: Instant,
    ) -> io::Result<u64> {
        self.verify_zero(proof, deadline)?;
        self.reserve_counter_inner(0, Some(proof), deadline)
    }

    fn reserve_counter_inner(
        &self,
        expected: u64,
        initial: Option<ZeroProof>,
        deadline: Instant,
    ) -> io::Result<u64> {
        let deadline = deadline.min(Instant::now() + crate::workflow_observations::OPERATION_BOUND);
        let next = expected
            .checked_add(1)
            .filter(|next| (expected != 0 || initial.is_some()) && *next < u64::MAX)
            .ok_or_else(|| invalid("ordinary counter cannot advance within qualified range"))?;
        check(deadline)?;
        let dir = self.directory()?;
        check(deadline)?;
        let prior =
            inspect(&dir, c"sequence")?.ok_or_else(|| invalid("ordinary counter missing"))?;
        if initial.is_some_and(|proof| proof.identity != self.identity() || proof.stamp != prior) {
            return Err(invalid("exclusive zero proof changed"));
        }
        let bytes = read_checked(
            &dir,
            c"sequence",
            64,
            Some(prior),
            Some(&|| check(deadline)),
        )?;
        if bytes != expected.to_string().as_bytes() {
            return Err(invalid("ordinary counter differs from admitted value"));
        }
        check(deadline)?;
        let mut scratch = Scratch::create(&dir, Some(prior))?;
        let next_bytes = next.to_string();
        scratch.file.write_all(next_bytes.as_bytes())?;
        #[cfg(test)]
        run_hook(&AFTER_STAGE);
        // A lost physical binding before publication must not start the
        // replace. Scratch cleanup always uses the original directory.
        self.validate()?;
        check(deadline)?;
        let published = scratch.publish_checked(c"sequence", Some(prior), || {
            #[cfg(test)]
            run_hook(&BEFORE_RENAME);
            self.validate()?;
            check(deadline)
        })?;
        #[cfg(test)]
        run_hook(&AFTER_PUBLISH);
        check(deadline)?;
        // Carry the exact verified publication stamp into the final read;
        // never re-baseline a changed inode or metadata after settlement.
        if (published.mode, published.uid, published.gid) != (prior.mode, prior.uid, prior.gid)
            || read_checked(
                &dir,
                c"sequence",
                64,
                Some(published),
                Some(&|| check(deadline)),
            )? != next_bytes.as_bytes()
        {
            return Err(invalid("published counter differs from reserved value"));
        }
        self.validate()?;
        check(deadline)?;
        Ok(next)
    }
}

#[cfg(test)]
thread_local! {
    static AFTER_STAGE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    static BEFORE_RENAME: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    static AFTER_PUBLISH: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(key: &'static std::thread::LocalKey<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>) {
    key.with(|hook| {
        if let Some(callback) = hook.borrow_mut().take() {
            callback();
        }
    });
}

#[cfg(test)]
mod tests;
