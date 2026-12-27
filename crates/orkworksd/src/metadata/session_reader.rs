//! Owned exact-session reads share the legacy decoder. Normal reads take no
//! mutation lock; corrupt-file quarantine uses the existing transaction lane.
//! Async consumers admit bounded work before spawning it.
use super::session_storage::{JsonRecordDir, SessionStorage};
use super::{MetadataStore, SessionMetadata};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Debug)]
pub(crate) struct SessionReader {
    root: PathBuf,
    records: JsonRecordDir,
    admission: Arc<Semaphore>,
    write_locks: SessionWriteLocks,
}
impl SessionReader {
    pub(super) fn new(
        root: &Path,
        storage: SessionStorage,
        write_locks: SessionWriteLocks,
    ) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_owned(),
            records: JsonRecordDir::sessions(root, storage),
            admission: Arc::new(Semaphore::new(8)),
            write_locks,
        })
    }
    pub(crate) fn try_admit(&self) -> Option<OwnedSemaphorePermit> {
        self.admission.clone().try_acquire_owned().ok()
    }
    pub(crate) fn storage(&self) -> SessionStorage {
        self.records.storage()
    }
    pub(crate) fn records_dir(&self) -> io::Result<&Path> {
        self.records.path()
    }
    #[cfg(test)]
    pub(super) fn records_dir_for_test(&self) -> &Path {
        self.records.path_for_test()
    }
    pub(crate) fn record_path(&self, id: &str) -> io::Result<PathBuf> {
        Ok(self.records_dir()?.join(format!("{id}.json")))
    }
    /// `Ok(None)` is an absent or undecodable record; a refusal is an error.
    pub(crate) fn try_read(&self, id: &str) -> io::Result<Option<SessionMetadata>> {
        let path = self.record_path(id)?;
        #[cfg(test)]
        testing::before_read(&path);
        Ok(self.read_path(&path))
    }
    /// For callers that act only on a record they find. A refusal is logged and
    /// yields no record, so do not use this to conclude a session was deleted.
    pub(crate) fn read(&self, id: &str) -> Option<SessionMetadata> {
        self.try_read(id).unwrap_or_else(|error| {
            tracing::error!(error_kind = ?error.kind(), "session record read refused");
            None
        })
    }
    pub(super) fn read_path(&self, path: &Path) -> Option<SessionMetadata> {
        MetadataStore::load_session_file(path, |data, error| {
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            // Quarantine is a mutation: share the existing transaction lane and
            // verify the bytes again so a repaired/replaced file is never moved.
            with_session_write_lock(&self.write_locks, &id, || {
                if crate::durable_file::read_metadata_string(path)
                    .ok()
                    .as_deref()
                    != Some(data)
                {
                    return;
                }
                #[cfg(test)]
                testing::before_rename(path);
                let quarantine = super::corrupt_session_path(path);
                match std::fs::rename(path, &quarantine) {
                    Ok(()) => {
                        tracing::warn!(category = ?error.classify(), "corrupt session file quarantined")
                    }
                    Err(rename_error) => {
                        tracing::warn!(category = ?error.classify(), error_kind = ?rename_error.kind(), "corrupt session file could not be quarantined")
                    }
                }
            });
        })
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
}

// One shared registry, including the original MetadataStore transaction paths.
pub(super) type SessionWriteLocks = Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>;
pub(super) fn session_write_lock(locks: &SessionWriteLocks, id: &str) -> Arc<Mutex<()>> {
    let mut locks = locks.lock().unwrap();
    if let Some(lock) = locks.get(id).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(id.to_owned(), Arc::downgrade(&lock));
    lock
}
pub(super) fn with_session_write_lock<T>(
    locks: &SessionWriteLocks,
    id: &str,
    operation: impl FnOnce() -> T,
) -> T {
    let lock = session_write_lock(locks, id);
    let guard = lock.lock().unwrap();
    let result = operation();
    drop(guard);
    release_session_write_lock(locks, id, &lock);
    result
}

pub(super) fn try_with_session_write_lock<T>(
    locks: &SessionWriteLocks,
    id: &str,
    operation: impl FnOnce() -> T,
) -> Option<T> {
    let lock = session_write_lock(locks, id);
    let result = match lock.try_lock() {
        Ok(_guard) => Some(operation()),
        Err(std::sync::TryLockError::WouldBlock) => None,
        Err(std::sync::TryLockError::Poisoned(error)) => panic!("{error}"),
    };
    release_session_write_lock(locks, id, &lock);
    result
}

fn release_session_write_lock(locks: &SessionWriteLocks, id: &str, lock: &Arc<Mutex<()>>) {
    let mut locks = locks.lock().unwrap();
    let remove = locks
        .get(id)
        .and_then(Weak::upgrade)
        .is_some_and(|registered| {
            Arc::ptr_eq(&registered, lock) && Arc::strong_count(&registered) == 2
        });
    if remove {
        locks.remove(id);
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{LazyLock, Mutex};
    use tokio::sync::oneshot;
    type Gate = (usize, oneshot::Sender<()>, std::sync::mpsc::Receiver<()>);
    static GATES: LazyLock<Mutex<HashMap<PathBuf, Gate>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    pub(crate) struct Pause {
        entered: Option<oneshot::Receiver<()>>,
        release: Option<std::sync::mpsc::Sender<()>>,
        key: PathBuf,
    }
    impl Pause {
        pub(crate) async fn entered(&mut self) {
            self.entered.take().unwrap().await.unwrap();
        }
    }
    impl Drop for Pause {
        fn drop(&mut self) {
            GATES.lock().unwrap().remove(&self.key);
            if let Some(tx) = self.release.take() {
                let _ = tx.send(());
            }
        }
    }
    pub(crate) fn hold_next_quarantine(path: PathBuf) -> Pause {
        hold(path, 0)
    }
    fn hold(path: PathBuf, skip: usize) -> Pause {
        let (tx, entered) = oneshot::channel();
        let (release, rx) = std::sync::mpsc::channel();
        assert!(GATES
            .lock()
            .unwrap()
            .insert(path.clone(), (skip, tx, rx))
            .is_none());
        Pause {
            entered: Some(entered),
            release: Some(release),
            key: path,
        }
    }
    pub(crate) fn hold_nth_read(path: &Path, nth: usize) -> Pause {
        assert!(nth > 0);
        hold(path.with_extension("json.before-read"), nth - 1)
    }
    pub(super) fn before_read(path: &Path) {
        before_quarantine(&path.with_extension("json.before-read"));
    }
    pub(crate) fn hold_next_rename(path: &Path) -> Pause {
        hold_next_quarantine(path.with_extension("json.before-quarantine-rename"))
    }
    pub(super) fn before_rename(path: &Path) {
        before_quarantine(&path.with_extension("json.before-quarantine-rename"));
    }
    pub(crate) fn before_quarantine(path: &Path) {
        let held = {
            let mut gates = GATES.lock().unwrap();
            if let Some((skip, _, _)) = gates.get_mut(path) {
                if *skip > 0 {
                    *skip -= 1;
                    return;
                }
            }
            gates.remove(path)
        };
        if let Some((_, entered, release)) = held {
            let _ = entered.send(());
            let _ = release.recv();
        }
    }
}
