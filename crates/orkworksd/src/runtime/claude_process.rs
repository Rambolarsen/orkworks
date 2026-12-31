//! Diagnostic evidence only. The original waiter remains the sole reaper.
use std::sync::{Arc, Weak};
use std::time::Instant;

/// Only the task holding the child owns this strong reference. Samples
/// never upgrade their weak reference, even temporarily.
pub(super) struct Owner {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    image: Arc<ImageSlot>,
    _lifetime: Arc<()>,
}

#[derive(Clone)]
pub(super) struct Root {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    image: Weak<ImageSlot>,
    pid: u32,
    start: (u64, u64),
    owner: Weak<()>,
}

pub(crate) struct Sample {
    pub(super) inventory_start: Option<u64>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) image: Weak<ImageSlot>,
    #[cfg(all(target_os = "macos", any(test, target_arch = "aarch64")))]
    pub(super) pid: u32,
    owner: Weak<()>,
    pub(super) at: Instant,
    pub(super) epoch: u64,
}

#[cfg(all(target_os = "macos", any(test, target_arch = "aarch64")))]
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
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let image = Arc::default();
        Some((
            Self {
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                image: Arc::downgrade(&image),
                pid,
                start,
                owner: Arc::downgrade(&owner),
            },
            Owner {
                _lifetime: owner,
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                image,
            },
        ))
    }

    pub(super) fn sample(&self, epoch: u64) -> Option<Sample> {
        let at = Instant::now();
        if self.owner.strong_count() == 0 || start_time(self.pid)? != self.start {
            return None;
        }
        Some(Sample {
            inventory_start: None,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            image: self.image.clone(),
            #[cfg(all(target_os = "macos", any(test, target_arch = "aarch64")))]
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

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
type ImageSlot = std::sync::OnceLock<Arc<crate::privacy_authority::InventoryImage>>;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl Owner {
    // Only waiters retain prepared images. Never hold the waiter lifetime
    // marker, registry or prompt fence while copying or validating a build.
    pub(super) fn verified(&self) -> bool {
        self.image
            .get()
            .is_some_and(|image| image.command().is_some())
    }
    pub(super) fn prepare(
        &self,
        pid: u32,
        store: Arc<crate::privacy_authority::Store>,
    ) -> tokio::task::JoinHandle<()> {
        use crate::privacy_authority::InventoryImage;
        static SHARED: tokio::sync::Mutex<Weak<InventoryImage>> =
            tokio::sync::Mutex::const_new(Weak::new());
        let slot = Arc::downgrade(&self.image);
        tokio::spawn(async move {
            prepare_image(slot.clone(), || async {
                let mut shared = SHARED.lock().await;
                if slot.strong_count() == 0 || !InventoryImage::supports(pid) {
                    return None;
                }
                if let Some(image) = shared.upgrade().filter(|i| i.current()) {
                    return Some(image);
                }
                let store = store.clone();
                let image = tokio::task::spawn_blocking(move || {
                    tokio::runtime::Handle::current().block_on(InventoryImage::prepare(&store))
                })
                .await
                .ok()??;
                let image = Arc::new(image);
                *shared = Arc::downgrade(&image);
                Some(image)
            })
            .await;
        })
    }
}

#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
async fn prepare_image<T, F: std::future::Future<Output = Option<Arc<T>>>>(
    slot: Weak<std::sync::OnceLock<Arc<T>>>,
    mut load: impl FnMut() -> F,
) {
    // A transient launch or catalog miss must not disable every later
    // comparison. Back off outside the shared lock and never retain a waiter.
    for attempt in 0..2 {
        if attempt == 1 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        if slot.strong_count() == 0 {
            return;
        }
        if let Some(image) = load().await {
            if let Some(slot) = slot.upgrade() {
                let _ = slot.set(image);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::ready, sync::OnceLock};

    #[tokio::test(start_paused = true)]
    async fn claude_preparation_recovers_a_missed_launch_check_once() {
        let slot = Arc::new(OnceLock::new());
        let mut attempts = 0;
        let started = tokio::time::Instant::now();
        prepare_image(Arc::downgrade(&slot), || {
            attempts += 1;
            assert_eq!(Arc::strong_count(&slot), 1);
            ready((attempts == 2).then(|| Arc::new(42)))
        })
        .await;
        assert_eq!(slot.get().map(Arc::as_ref), Some(&42));
        assert_eq!(attempts, 2);
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn claude_preparation_stops_on_success_or_persistent_failure() {
        for success in [true, false] {
            let slot = Arc::new(OnceLock::new());
            let mut attempts = 0;
            prepare_image(Arc::downgrade(&slot), || {
                attempts += 1;
                ready(success.then(|| Arc::new(42)))
            })
            .await;
            assert_eq!(attempts, if success { 1 } else { 2 });
            assert_eq!(slot.get().is_some(), success);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn claude_preparation_does_not_retry_for_a_departed_waiter() {
        let mut owner = Some(Arc::new(OnceLock::new()));
        let slot = Arc::downgrade(owner.as_ref().unwrap());
        prepare_image(slot, || {
            drop(owner.take().expect("only the first attempt has a waiter"));
            ready(None::<Arc<u8>>)
        })
        .await;
        assert!(owner.is_none());
    }
}
