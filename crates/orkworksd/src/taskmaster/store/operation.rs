//! Shared process-local admission; never wait for store I/O under app guards.
use super::{StoreError, StoredRecommendation};
use crate::session_projection::SessionFileStamp;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
};

const BUSY: u64 = 1;
const SQL: u64 = 2;
// Low bits remain admission flags. Every completed operation advances the
// epoch; preview readers never claim BUSY or delay the ordinary owner.
const EPOCH_STEP: u64 = 4;
const EPOCH_MAX: u64 = u64::MAX & !(BUSY | SQL);
const MAX_CACHED_RECOMMENDATIONS: usize = 4096;

struct CachedRecommendation {
    stamp: SessionFileStamp,
    record: Arc<StoredRecommendation>,
}

#[derive(Default)]
struct RecommendationFileCache {
    entries: HashMap<OsString, CachedRecommendation>,
}

pub(super) struct Owner {
    state: AtomicU64,
    released: tokio::sync::Notify,
    file_cache: Mutex<RecommendationFileCache>,
    #[cfg(test)]
    disk_reads: AtomicUsize,
}
pub(super) struct Operation {
    owner: Arc<Owner>,
}
impl Owner {
    pub(super) fn claim(self: &Arc<Self>) -> Result<Operation, StoreError> {
        self.state
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |state| {
                (state & (BUSY | SQL) == 0).then_some(state | BUSY)
            })
            .map_err(|state| {
                if state & BUSY != 0 {
                    StoreError::Busy
                } else {
                    StoreError::SqlAuthorityRequired
                }
            })?;
        Ok(Operation {
            owner: self.clone(),
        })
    }
    pub(super) fn claim_sql(self: &Arc<Self>) -> Result<Operation, StoreError> {
        self.state
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |state| {
                (state & BUSY == 0).then_some(state | BUSY)
            })
            .map_err(|_| StoreError::Busy)?;
        Ok(Operation {
            owner: self.clone(),
        })
    }
    pub(super) fn preview_epoch(&self) -> Option<u64> {
        let state = self.state.load(Ordering::Acquire);
        (state & (BUSY | SQL) == 0 && state != EPOCH_MAX).then_some(state)
    }
    pub(super) async fn wait_until_available(&self) {
        loop {
            let released = self.released.notified();
            tokio::pin!(released);
            // Register before checking busy, including releases before awaiting.
            released.as_mut().enable();
            if self.state.load(Ordering::Acquire) & BUSY == 0 {
                return;
            }
            released.await;
        }
    }

    pub(super) fn get_cached_file(
        &self,
        name: &OsStr,
        stamp: &SessionFileStamp,
    ) -> Option<Arc<StoredRecommendation>> {
        let cache = self.file_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entries
            .get(name)
            .filter(|entry| &entry.stamp == stamp)
            .map(|entry| Arc::clone(&entry.record))
    }

    pub(super) fn insert_cached_file(
        &self,
        name: OsString,
        stamp: SessionFileStamp,
        record: Arc<StoredRecommendation>,
    ) {
        let mut cache = self.file_cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.entries.len() >= MAX_CACHED_RECOMMENDATIONS && !cache.entries.contains_key(&name) {
            return;
        }
        cache
            .entries
            .insert(name, CachedRecommendation { stamp, record });
    }

    pub(super) fn invalidate_file(&self, name: &OsStr) {
        let mut cache = self.file_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.remove(name);
        #[cfg(any(target_os = "macos", windows))]
        if let Some(target_str) = name.to_str() {
            cache.entries.retain(|key, _| {
                key.to_str()
                    .is_none_or(|key_str| !key_str.eq_ignore_ascii_case(target_str))
            });
        }
    }

    pub(super) fn retain_cached_files(&self, seen: &HashSet<OsString>) {
        let mut cache = self.file_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.retain(|key, _| seen.contains(key));
    }

    pub(super) fn clear_file_cache(&self) {
        let mut cache = self.file_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.entries.clear();
    }

    #[cfg(test)]
    pub(super) fn record_disk_read(&self) {
        self.disk_reads.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn disk_read_count(&self) -> usize {
        self.disk_reads.load(Ordering::Relaxed)
    }
}
impl Operation {
    // Exclusive busy ownership makes the monotonic transition indivisible
    // with respect to all claims, without I/O, waiting or fallible allocation.
    pub(super) fn revoke_legacy(&self) {
        self.owner.state.fetch_or(SQL, Ordering::Release);
        self.owner.clear_file_cache();
    }
}
impl Drop for Operation {
    fn drop(&mut self) {
        let _ = self
            .owner
            .state
            .fetch_update(Ordering::Release, Ordering::Relaxed, |state| {
                let epoch = state & EPOCH_MAX;
                Some(epoch.saturating_add(EPOCH_STEP).min(EPOCH_MAX) | (state & SQL))
            });
        self.owner.released.notify_waiters();
    }
}

pub(super) fn for_root(root: &Path) -> Result<Arc<Owner>, StoreError> {
    static OWNERS: OnceLock<Mutex<HashMap<PathBuf, Weak<Owner>>>> = OnceLock::new();
    let mut owners = OWNERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| {
            StoreError::Io(io::Error::other(
                "recommendation owner registry unavailable",
            ))
        })?;
    owners.retain(|_, owner| owner.strong_count() > 0);
    if let Some(owner) = owners.get(root).and_then(Weak::upgrade) {
        return Ok(owner);
    }
    let owner = Arc::new(Owner {
        state: AtomicU64::new(0),
        released: tokio::sync::Notify::new(),
        file_cache: Mutex::new(RecommendationFileCache::default()),
        #[cfg(test)]
        disk_reads: AtomicUsize::new(0),
    });
    owners.insert(root.into(), Arc::downgrade(&owner));
    Ok(owner)
}
