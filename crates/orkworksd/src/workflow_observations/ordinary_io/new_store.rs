//! Source-only positive exclusive-creation proof, never recovery from absence.
//! The caller owns the original root reservation before mkdir and keeps it
//! through child enrollment and initialization. POSIX mkdirat does not return
//! a descriptor: immediately open the child under managed-owner exclusion,
//! then recheck currentness. Arbitrary external namespace edits are outside
//! this profile; observed changes refuse, without cleanup or rollback.
use super::*;
use crate::held_dir::{identity, HeldDir};

pub(in crate::workflow_observations) struct NewStoreRoot {
    canonical: PathBuf,
    root: HeldDir,
    lease: Arc<WorkspaceLease>,
    identity: (u64, u64),
}

pub(in crate::workflow_observations) struct CreatedStore(OrdinaryIo);

#[derive(Clone, Copy)]
pub(in crate::workflow_observations) struct ZeroProof {
    pub(super) identity: PhysicalIdentity,
    pub(super) stamp: Stamp,
}

const CHILD: &CStr = c"workflow-observations";

impl NewStoreRoot {
    pub(in crate::workflow_observations) fn prepare(
        root: &Path,
        lease: Arc<WorkspaceLease>,
        deadline: Instant,
    ) -> io::Result<Self> {
        check_starting_deadline(deadline)?;
        let canonical = fs::canonicalize(root)?;
        let root = HeldDir::open(&canonical)?;
        let identity = identity(root.file())?;
        let result = Self {
            canonical,
            root,
            lease,
            identity,
        };
        result.verify_absent(deadline)?;
        Ok(result)
    }

    pub(in crate::workflow_observations) fn canonical_root(&self) -> &Path {
        &self.canonical
    }

    pub(in crate::workflow_observations) fn identity(&self) -> (u64, u64) {
        self.identity
    }

    fn verify_absent(&self, deadline: Instant) -> io::Result<()> {
        check_starting_deadline(deadline)?;
        let current = HeldDir::open(&self.canonical)?;
        if identity(current.file())? != self.identity {
            return Err(invalid("new observation root changed"));
        }
        self.lease.validate_directory(self.root.file())?;
        reject_markers(self.root.file(), deadline)?;
        match classify_existing(self.root.file(), CHILD) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(invalid("observation directory is not exclusively new")),
        }
        check_starting_deadline(deadline)
    }

    /// Only after the original root reservation; never adopt EEXIST.
    pub(in crate::workflow_observations) fn create(
        self,
        deadline: Instant,
    ) -> io::Result<CreatedStore> {
        #[cfg(test)]
        run_hook(&BEFORE_NEW_DIRECTORY);
        self.verify_absent(deadline)?;
        // SAFETY: retained directory and fixed NUL-terminated child component.
        // mkdirat is exclusive and uses ordinary mkdir mode (umask applies).
        if unsafe { libc::mkdirat(self.root.file().as_raw_fd(), CHILD.as_ptr(), 0o777) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let anchor = Anchor::from_pinned_root(self.root)?;
        let io = OrdinaryIo::from_anchor(self.canonical, self.lease, anchor)?;
        if io.identity().root != self.identity {
            return Err(invalid("new observation root changed"));
        }
        Ok(CreatedStore(io))
    }
}

impl CreatedStore {
    pub(in crate::workflow_observations) fn io(&self) -> &OrdinaryIo {
        &self.0
    }

    pub(in crate::workflow_observations) fn into_io(self) -> OrdinaryIo {
        self.0
    }

    /// Only the exclusively created child can initialize. The registry caller
    /// retains its original admission and enrolls this exact child first.
    pub(in crate::workflow_observations) fn initialize(
        &self,
        deadline: Instant,
    ) -> io::Result<ZeroProof> {
        let io = self.io();
        #[cfg(test)]
        run_hook(&AFTER_NEW_DIRECTORY);
        io.reject_sql_markers(deadline)?;
        let root = io.anchor.checked_current_root(&io.root, &io.lease)?;
        root.sync_all()?;
        io.with_verified_inventory(deadline, |inventory| {
            if inventory.counter.is_some() || !inventory.segments.is_empty() {
                return Err(invalid("new observation storage is not empty"));
            }
            Ok(())
        })?;
        io.reject_sql_markers(deadline)?;
        let dir = io.directory()?;
        check_starting_deadline(deadline)?;
        // Exclusive creation, never replace or repair an existing counter.
        let mut file = open_at(
            &dir,
            c"sequence",
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )?;
        let initial = stamp(&file)?;
        if initial.len != 0 {
            return Err(invalid("exclusive counter creation was not empty"));
        }
        io.reject_sql_markers(deadline)?;
        verify(&dir, c"sequence", Some(initial))?;
        check_starting_deadline(deadline)?;
        file.write_all(b"0")?;
        file.sync_all()?;
        #[cfg(test)]
        run_hook(&AFTER_ZERO_FILE_SYNC);
        let published = stamp(&file);
        // Creation already occurred: attempt directory settlement before
        // returning uncertainty for the captured final file metadata.
        dir.sync_all()?;
        let published = published?;
        if published.len != 1
            || (
                published.identity,
                published.mode,
                published.uid,
                published.gid,
            ) != (initial.identity, initial.mode, initial.uid, initial.gid)
        {
            return Err(invalid("exclusive zero changed during initialization"));
        }
        let proof = ZeroProof {
            identity: io.identity(),
            stamp: published,
        };
        #[cfg(test)]
        run_hook(&AFTER_ZERO_PUBLICATION);
        io.verify_zero(proof, deadline)?;
        Ok(proof)
    }
}

impl OrdinaryIo {
    /// A qualified zero is unique to the new lifetime and exact initial
    /// counter. No legitimate 0→0 rewrite exists. Never re-baseline it.
    pub(in crate::workflow_observations) fn verify_zero(
        &self,
        proof: ZeroProof,
        deadline: Instant,
    ) -> io::Result<()> {
        if proof.identity != self.identity() {
            return Err(invalid("zero belongs to another observation directory"));
        }
        self.reject_sql_markers(deadline)?;
        let dir = self.directory()?;
        verify(&dir, c"sequence", Some(proof.stamp))?;
        self.with_verified_inventory(deadline, |inventory| {
            if inventory.counter.as_deref() != Some(b"0") || !inventory.segments.is_empty() {
                return Err(invalid("new observation zero is not empty"));
            }
            Ok(())
        })?;
        verify(&dir, c"sequence", Some(proof.stamp))?;
        self.reject_sql_markers(deadline)
    }
}

#[cfg(test)]
thread_local! {
    pub(in crate::workflow_observations) static BEFORE_NEW_DIRECTORY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(in crate::workflow_observations) static AFTER_NEW_DIRECTORY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(in crate::workflow_observations) static AFTER_ZERO_FILE_SYNC: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(in crate::workflow_observations) static AFTER_ZERO_PUBLICATION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(key: &'static std::thread::LocalKey<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>) {
    key.with(|hook| {
        let callback = hook.borrow_mut().take();
        if let Some(callback) = callback {
            callback();
        }
    });
}
