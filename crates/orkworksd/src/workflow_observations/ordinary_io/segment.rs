//! The prepared segment is tied to its original physical directory and leaf
//! evidence. No operation may re-baseline a changed target after preparation.
use super::*;
use crate::workflow_observations::{SegmentWrite, MAX_SEGMENT_BYTES};

pub(in crate::workflow_observations) struct PreparedSegment {
    dir: File,
    name: CString,
    identity: PhysicalIdentity,
    prior: Option<Stamp>,
    raw: Option<Vec<u8>>,
}

impl PreparedSegment {
    pub(in crate::workflow_observations) fn raw(&self) -> Option<&[u8]> {
        self.raw.as_deref()
    }

    pub(in crate::workflow_observations) fn len(&self) -> u64 {
        self.prior.map_or(0, |stamp| stamp.len)
    }
}

impl OrdinaryIo {
    pub(in crate::workflow_observations) fn supports_segment(
        &self,
        session: &str,
    ) -> io::Result<bool> {
        let name = Entry::Segment(session).name()?;
        Ok(name.to_bytes().len() <= component_limit(&self.directory()?)?)
    }

    pub(in crate::workflow_observations) fn prepare_segment(
        &self,
        session: &str,
        deadline: Instant,
    ) -> io::Result<PreparedSegment> {
        self.reject_sql_markers(deadline)?;
        let dir = self.directory()?;
        let name = Entry::Segment(session).name()?;
        validate_component_length(&dir, &name)?;
        let prior = inspect(&dir, &name)?;
        let raw = prior
            .map(|stamp| {
                read_checked(
                    &dir,
                    &name,
                    MAX_SEGMENT_BYTES as usize,
                    Some(stamp),
                    Some(&|| check_starting_deadline(deadline)),
                )
            })
            .transpose()?;
        let witness = PreparedSegment {
            dir,
            name,
            identity: self.identity(),
            prior,
            raw,
        };
        self.verify_prepared(&witness, deadline)?;
        Ok(witness)
    }

    pub(in crate::workflow_observations) fn verify_prepared(
        &self,
        witness: &PreparedSegment,
        deadline: Instant,
    ) -> io::Result<()> {
        if witness.identity != self.identity() {
            return Err(invalid("observation segment has different binding"));
        }
        self.reject_sql_markers(deadline)?;
        verify(&witness.dir, &witness.name, witness.prior)?;
        self.reject_sql_markers(deadline)
    }

    pub(in crate::workflow_observations) fn persist_prepared(
        &self,
        witness: &mut PreparedSegment,
        effect: SegmentWrite<'_>,
        deadline: Instant,
    ) -> io::Result<()> {
        self.verify_prepared(witness, deadline)?;
        let dir = &witness.dir;
        let name = &witness.name;
        let prior = witness.prior;
        let (published, expected) = match effect {
            SegmentWrite::Append(line) => {
                let mut expected = witness.raw.take().unwrap_or_default();
                let offset = expected.len();
                expected.extend_from_slice(line.as_bytes());
                expected.push(b'\n');
                if expected.len() as u64 > MAX_SEGMENT_BYTES {
                    return Err(invalid("observation segment exceeds bound"));
                }
                let published = append_at(dir, name, prior, &expected[offset..], || {
                    self.reject_sql_markers(deadline)
                })?;
                (published, expected)
            }
            SegmentWrite::Replace(bytes) => {
                if bytes.len() as u64 > MAX_SEGMENT_BYTES {
                    return Err(invalid("observation segment exceeds bound"));
                }
                let mut scratch = Scratch::create(dir, prior)?;
                scratch.file.write_all(bytes)?;
                let published =
                    scratch.publish_checked(name, prior, || self.reject_sql_markers(deadline))?;
                (published, bytes.to_vec())
            }
        };
        if prior.is_some_and(|old| {
            (old.mode, old.uid, old.gid) != (published.mode, published.uid, published.gid)
        }) || read_checked(
            dir,
            name,
            MAX_SEGMENT_BYTES as usize,
            Some(published),
            Some(&|| check_starting_deadline(deadline)),
        )? != expected
        {
            return Err(invalid(
                "published observation differs from expected segment",
            ));
        }
        witness.prior = Some(published);
        witness.raw = Some(expected);
        self.verify_prepared(witness, deadline)
    }
}

impl OrdinaryIo {
    /// Durable deletion uses only the exact prepared leaf or the proved
    /// absence. Sync the original child and root even if unlink settlement
    /// reports an error, and never re-baseline any replacement operand.
    pub(in crate::workflow_observations) fn remove_prepared(
        &self,
        witness: &mut PreparedSegment,
        deadline: Instant,
    ) -> io::Result<()> {
        self.verify_prepared(witness, deadline)?;
        let root = self.anchor.checked_current_root(&self.root, &self.lease)?;
        let dir = &witness.dir;
        let name = &witness.name;
        let removal = if let Some(expected) = witness.prior {
            let original = open_at(dir, name, libc::O_RDONLY)?;
            self.reject_sql_markers(deadline)?;
            remove_expected(dir, name, &original, expected)
        } else {
            Ok(())
        };
        // A failed post-unlink check can follow an actual effect. Attempt
        // both durability syncs before returning uncertainty.
        let settled = settle_removal(dir, &root);
        removal?;
        settled?;
        witness.prior = None;
        witness.raw = None;
        self.verify_prepared(witness, deadline)
    }

    /// Match the durable ordinary cleanup contract for a valid session ID
    /// whose exact filename cannot exist on this directory. Never truncate
    /// the component or try to unlink an alias.
    pub(in crate::workflow_observations) fn settle_impossible_segment(
        &self,
        session: &str,
        deadline: Instant,
    ) -> io::Result<()> {
        self.reject_sql_markers(deadline)?;
        let root = self.anchor.checked_current_root(&self.root, &self.lease)?;
        let dir = self.directory()?;
        let name = Entry::Segment(session).name()?;
        let verify_absence = || {
            if name.to_bytes().len() <= component_limit(&dir)? {
                return Err(invalid("observation filename may exist"));
            }
            self.reject_sql_markers(deadline)
        };
        verify_absence()?;
        settle_removal(&dir, &root)?;
        verify_absence()
    }
}

fn settle_removal(dir: &File, root: &File) -> io::Result<()> {
    let sync = |file: &File, _root: bool| {
        #[cfg(test)]
        DELETION_SYNC_HOOK.with(|hook| {
            if let Some(callback) = hook.borrow_mut().as_mut() {
                callback(file, _root)?;
            }
            Ok::<(), io::Error>(())
        })?;
        file.sync_all()
    };
    let child = sync(dir, false);
    let parent = sync(root, true);
    child?;
    parent
}

#[cfg(test)]
thread_local! {
    pub(in crate::workflow_observations) static DELETION_SYNC_HOOK: std::cell::RefCell<Option<Box<dyn FnMut(&File, bool) -> io::Result<()>>>> =
        std::cell::RefCell::new(None);
}
