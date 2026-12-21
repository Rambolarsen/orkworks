//! Diagnostic evidence only. The original waiter remains the sole reaper.
use std::sync::{Arc, Weak};
use std::time::Instant;

/// Only the task holding the child owns this strong reference. Samples
/// never upgrade their weak reference, even temporarily.
pub(super) struct Owner {
    _lifetime: Arc<()>,
}

#[derive(Clone)]
pub(super) struct Root {
    pid: u32,
    start: (u64, u64),
    owner: Weak<()>,
}

pub(crate) struct Sample {
    #[cfg(all(test, target_os = "macos"))]
    pub(super) pid: u32,
    owner: Weak<()>,
    pub(super) at: Instant,
    pub(super) epoch: u64,
}

#[cfg(all(test, target_os = "macos"))]
impl Sample {
    pub(super) fn continues(&self, earlier: &Self) -> bool {
        self.at >= earlier.at
            && self.epoch == earlier.epoch
            && self.pid == earlier.pid
            && self.owner.ptr_eq(&earlier.owner)
            && self.owner.strong_count() != 0
    }
}

impl Root {
    pub(super) fn capture(child: &dyn portable_pty::Child) -> Option<(Self, Owner)> {
        let pid = child.process_id()?;
        let start = start_time(pid)?;
        let owner = Arc::new(());
        Some((
            Self {
                pid,
                start,
                owner: Arc::downgrade(&owner),
            },
            Owner { _lifetime: owner },
        ))
    }

    pub(super) fn sample(&self, epoch: u64) -> Option<Sample> {
        let at = Instant::now();
        if self.owner.strong_count() == 0 || start_time(self.pid)? != self.start {
            return None;
        }
        Some(Sample {
            #[cfg(all(test, target_os = "macos"))]
            pid: self.pid,
            owner: self.owner.clone(),
            at,
            epoch,
        })
    }

    // Recheck after acquiring the transition fence. A stale snapshot must
    // not count for another launch or after wait() delivered a result.
    pub(super) fn matches(&self, sample: &Sample) -> bool {
        self.owner.ptr_eq(&sample.owner) && self.owner.strong_count() != 0
    }
}

#[cfg(target_os = "macos")]
fn start_time(pid: u32) -> Option<(u64, u64)> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let target = i32::try_from(pid).ok().filter(|n| *n > 0)?;
    // SAFETY: the flavor selects proc_bsdinfo, and the exclusive buffer
    // has the exact requested size. Never read a partial or failed result.
    let written = unsafe {
        libc::proc_pidinfo(
            target,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: a full record was returned. All fields are integer data.
    let info = unsafe { info.assume_init() };
    (info.pbi_pid == pid
        && info.pbi_ppid == std::process::id()
        && matches!(info.pbi_status, libc::SRUN | libc::SSLEEP)
        && info.pbi_start_tvsec != 0
        && info.pbi_start_tvusec < 1_000_000)
        .then_some((info.pbi_start_tvsec, info.pbi_start_tvusec))
}

#[cfg(not(target_os = "macos"))]
fn start_time(_: u32) -> Option<(u64, u64)> {
    None
}
