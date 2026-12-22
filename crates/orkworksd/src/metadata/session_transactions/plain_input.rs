//! The narrow, already-published plain-input directory sync receipt (ADR 0075).
use std::{fs::File, io};

#[must_use = "the accepted input owner must settle the published directory sync"]
pub(crate) struct PlainInputDirectorySync {
    directory: File,
    #[cfg(all(test, unix))]
    target: std::path::PathBuf,
}

impl PlainInputDirectorySync {
    pub(crate) fn finish(self) -> io::Result<()> {
        #[cfg(all(test, unix))]
        note_deferred_sync(&self.target);
        #[cfg(all(test, unix))]
        crate::metadata::atomic_write::testing::before_sync(
            crate::metadata::atomic_write::testing::SyncPoint::Directory,
            &self.target,
        )?;
        self.directory.sync_all()
    }
}

#[cfg(all(test, unix))]
mod probe {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc, LazyLock, Mutex,
        },
    };
    static OBSERVERS: LazyLock<Mutex<HashMap<PathBuf, Arc<AtomicUsize>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    pub(crate) struct DeferredSyncProbe {
        target: PathBuf,
        count: Arc<AtomicUsize>,
    }
    impl DeferredSyncProbe {
        pub(crate) fn count(&self) -> usize {
            self.count.load(Ordering::Relaxed)
        }
    }
    impl Drop for DeferredSyncProbe {
        fn drop(&mut self) {
            OBSERVERS.lock().unwrap().remove(&self.target);
        }
    }
    pub(crate) fn observe_deferred_sync(target: PathBuf) -> DeferredSyncProbe {
        let count = Arc::new(AtomicUsize::new(0));
        assert!(OBSERVERS
            .lock()
            .unwrap()
            .insert(target.clone(), count.clone())
            .is_none());
        DeferredSyncProbe { target, count }
    }
    pub(super) fn note_deferred_sync(target: &Path) {
        if let Some(count) = OBSERVERS.lock().unwrap().get(target) {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }
}
#[cfg(all(test, unix))]
use probe::note_deferred_sync;
#[cfg(all(test, unix))]
pub(crate) use probe::observe_deferred_sync;

#[cfg(unix)]
mod unix {
    use super::PlainInputDirectorySync;
    use crate::metadata::session_transactions::{
        decode_revisioned_record, SessionTransactionError,
    };
    use crate::{
        metadata::{MetadataStore, SessionMetadata},
        workspace_runtime::WorkspaceLease,
    };
    use std::{
        ffi::{CStr, CString},
        fs::{File, OpenOptions},
        io::{self, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
        path::Path,
    };

    // This bound only controls optimization eligibility; the ordinary writer
    // remains authoritative for larger/unqualified records.
    const LIMIT: u64 = 1024 * 1024;
    const DIRECTORY_FLAGS: libc::c_int = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    fn invalid() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "plain input publication binding changed",
        )
    }
    fn identity(file: &File) -> io::Result<(u64, u64)> {
        let metadata = file.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }
    fn open_child(
        directory: &File,
        name: &CStr,
        flags: libc::c_int,
        mode: libc::c_uint,
    ) -> io::Result<File> {
        // SAFETY: the directory FD is live, name is a single validated C leaf,
        // and the flags/mode are chosen by the fixed callers below.
        let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, mode) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat returned a new, uniquely owned FD.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    fn entry_identity(directory: &File, name: &CStr) -> io::Result<(u64, u64)> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: live directory FD, valid leaf and writable stat.
        if unsafe {
            libc::fstatat(
                directory.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fstatat succeeded and initialized stat.
        let stat = unsafe { stat.assume_init() };
        Ok((stat.st_dev as u64, stat.st_ino as u64))
    }
    fn bind(root: &Path, lease: &WorkspaceLease) -> io::Result<File> {
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY_FLAGS)
            .open(root)?;
        lease.validate_directory(&directory)?;
        open_child(&directory, c"sessions", libc::O_RDONLY | DIRECTORY_FLAGS, 0)
    }
    fn read_record(directory: &File, name: &CStr) -> io::Result<(File, Vec<u8>)> {
        let file = open_child(
            directory,
            name,
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        (&file).take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(invalid());
        }
        Ok((file, bytes))
    }

    struct Staged<'a> {
        directory: &'a File,
        name: CString,
        file: File,
        renamed: bool,
    }
    impl<'a> Staged<'a> {
        fn create(directory: &'a File) -> io::Result<Self> {
            let mut random = [0; 16];
            getrandom::fill(&mut random)
                .map_err(|_| io::Error::other("plain input temporary name unavailable"))?;
            let name = CString::new(format!(".orkworks-write-{}.tmp", hex::encode(random)))
                .map_err(io::Error::other)?;
            let file = open_child(
                directory,
                &name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o666,
            )?;
            Ok(Self {
                directory,
                name,
                file,
                renamed: false,
            })
        }
        fn publish(mut self, name: &CStr) -> io::Result<()> {
            if identity(&self.file)? != entry_identity(self.directory, &self.name)? {
                return Err(invalid());
            }
            // SAFETY: both names are single leaves on the same validated live FD.
            if unsafe {
                libc::renameat(
                    self.directory.as_raw_fd(),
                    self.name.as_ptr(),
                    self.directory.as_raw_fd(),
                    name.as_ptr(),
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            self.renamed = true;
            Ok(())
        }
    }
    impl Drop for Staged<'_> {
        fn drop(&mut self) {
            if !self.renamed
                && identity(&self.file)
                    .ok()
                    .is_some_and(|id| entry_identity(self.directory, &self.name).ok() == Some(id))
            {
                // SAFETY: exact owned stage leaf on the live bound directory;
                // unlinkat flags zero never follows or recurses.
                unsafe {
                    libc::unlinkat(self.directory.as_raw_fd(), self.name.as_ptr(), 0);
                }
            }
        }
    }

    impl MetadataStore {
        /// None means the profile/record is not eligible *before* staging.
        /// After staging starts, errors are terminal for this mutation.
        pub(crate) fn try_publish_plain_last_input(
            &self,
            id: &str,
            line: &str,
            lease: &WorkspaceLease,
            eligible: impl FnOnce(&SessionMetadata) -> bool,
        ) -> Result<Option<PlainInputDirectorySync>, SessionTransactionError> {
            // This path opens the record directory by descriptor. A refusal is
            // terminal, not a fallback to the ordinary writer.
            self.session_storage().require_json()?;
            if id.is_empty()
                || id.len() > 256
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            {
                return Ok(None);
            }
            let name = CString::new(format!("{id}.json")).map_err(io::Error::other)?;
            self.with_session_write_lock(id, || {
                let root = self.root_path();
                let Ok(directory) = bind(&root, lease) else {
                    return Ok(None);
                };
                let Ok((original, original_bytes)) = read_record(&directory, &name) else {
                    return Ok(None);
                };
                let Ok(mut record) = decode_revisioned_record(&original_bytes, id) else {
                    return Ok(None);
                };
                record.metadata.provenance.hydrate_legacy(
                    &record.metadata.metadata_source,
                    record.metadata.metadata_confidence,
                    original.metadata().ok().and_then(|m| m.modified().ok()),
                );
                if !eligible(&record.metadata) {
                    return Ok(None);
                }
                record.revision = record.revision.next()?;
                record.metadata.last_user_input = Some(line.to_owned());
                let bytes = serde_json::to_vec_pretty(&record).map_err(io::Error::other)?;
                if bytes.len() as u64 > LIMIT {
                    return Ok(None);
                }
                #[cfg(test)]
                let target = self.sessions_dir().join(format!("{id}.json"));
                #[cfg(test)]
                crate::metadata::atomic_write::testing::check_staging(&target)?;
                let mut staged = Staged::create(&directory)?;
                staged.file.write_all(&bytes)?;
                #[cfg(test)]
                crate::metadata::atomic_write::testing::before_sync(
                    crate::metadata::atomic_write::testing::SyncPoint::File,
                    &target,
                )?;
                staged.file.sync_all()?;
                let current_directory = bind(&root, lease)?;
                if identity(&current_directory)? != identity(&directory)? {
                    return Err(invalid().into());
                }
                let (current, current_bytes) = read_record(&directory, &name)?;
                if identity(&original)? != identity(&current)?
                    || original_bytes != current_bytes
                    || entry_identity(&directory, &name)? != identity(&current)?
                {
                    return Err(SessionTransactionError::Conflict);
                }
                staged.publish(&name)?;
                Ok(Some(PlainInputDirectorySync {
                    directory,
                    #[cfg(test)]
                    target,
                }))
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::metadata::atomic_write::testing::{self, SyncPoint};
        const ID: &str = "plain-input-record";
        fn fixture() -> (tempfile::TempDir, MetadataStore, WorkspaceLease) {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("metadata");
            let lease = WorkspaceLease::acquire(&root).unwrap();
            let store = MetadataStore::new(&root);
            let mut meta = crate::test_support::test_session_metadata(
                ID,
                "existing title",
                ".",
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            store.write_session(&meta);
            (dir, store, lease)
        }
        fn target(store: &MetadataStore) -> std::path::PathBuf {
            store.sessions_dir().join(format!("{ID}.json"))
        }

        #[test]
        fn plain_input_wrong_lease_or_ineligible_record_refuses_before_staging() {
            let (_dir, store, lease) = fixture();
            let other = tempfile::tempdir().unwrap();
            let unrelated = WorkspaceLease::acquire(other.path()).unwrap();
            let old = std::fs::read(target(&store)).unwrap();
            assert!(store
                .try_publish_plain_last_input(ID, "new", &unrelated, |_| true)
                .unwrap()
                .is_none());
            assert!(store
                .try_publish_plain_last_input(ID, "new", &lease, |_| false)
                .unwrap()
                .is_none());
            assert_eq!(std::fs::read(target(&store)).unwrap(), old);
            assert_eq!(std::fs::read_dir(store.sessions_dir()).unwrap().count(), 1);
        }

        #[test]
        fn plain_input_prepublication_failure_preserves_bytes_and_cleans_stage() {
            let (_dir, store, lease) = fixture();
            let old = std::fs::read(target(&store)).unwrap();
            let _hook = testing::install(|point, _| {
                if point == SyncPoint::File {
                    Err(io::Error::other("fixture file sync failed"))
                } else {
                    Ok(())
                }
            });
            assert!(store
                .try_publish_plain_last_input(ID, "new", &lease, |_| true)
                .is_err());
            assert_eq!(std::fs::read(target(&store)).unwrap(), old);
            assert_eq!(std::fs::read_dir(store.sessions_dir()).unwrap().count(), 1);
        }

        #[test]
        fn plain_input_replaced_root_before_publication_refuses_and_cleans_only_owned_stage() {
            let (dir, store, lease) = fixture();
            let root = store.root_path();
            let old_root = dir.path().join("retired");
            let before = std::fs::read(target(&store)).unwrap();
            let root_for_hook = root.clone();
            let old_for_hook = old_root.clone();
            let _hook = testing::install(move |point, _| {
                if point == SyncPoint::File {
                    std::fs::rename(&root_for_hook, &old_for_hook)?;
                    std::fs::create_dir_all(root_for_hook.join("sessions"))?;
                    std::fs::write(
                        root_for_hook.join("sessions").join(format!("{ID}.json")),
                        b"replacement fixture",
                    )?;
                }
                Ok(())
            });
            assert!(store
                .try_publish_plain_last_input(ID, "new", &lease, |_| true)
                .is_err());
            assert_eq!(
                std::fs::read(target(&store)).unwrap(),
                b"replacement fixture"
            );
            assert_eq!(
                std::fs::read(old_root.join("sessions").join(format!("{ID}.json"))).unwrap(),
                before
            );
            assert_eq!(
                std::fs::read_dir(old_root.join("sessions"))
                    .unwrap()
                    .count(),
                1
            );
        }

        #[test]
        fn plain_input_deferred_sync_does_not_recreate_deleted_record() {
            let (_dir, store, lease) = fixture();
            let receipt = store
                .try_publish_plain_last_input(ID, "new", &lease, |_| true)
                .unwrap()
                .unwrap();
            store.delete_session(ID).unwrap();
            receipt.finish().unwrap();
            assert!(!target(&store).exists());
        }

        #[test]
        fn plain_input_changed_record_before_rename_never_overwrites_new_bytes() {
            let (_dir, store, lease) = fixture();
            let path = target(&store);
            let path_for_hook = path.clone();
            let _hook = testing::install(move |point, _| {
                if point == SyncPoint::File {
                    std::fs::write(&path_for_hook, b"new fixture bytes")?;
                }
                Ok(())
            });
            assert!(matches!(
                store.try_publish_plain_last_input(ID, "new", &lease, |_| true),
                Err(SessionTransactionError::Conflict)
            ));
            assert_eq!(std::fs::read(path).unwrap(), b"new fixture bytes");
            assert_eq!(std::fs::read_dir(store.sessions_dir()).unwrap().count(), 1);
        }

        #[test]
        fn plain_input_sync_receipt_keeps_exact_old_directory_not_lease_or_path() {
            let (dir, store, lease) = fixture();
            let mut before = store.try_read_revisioned_session(ID).unwrap().unwrap();
            before.revision = before.revision.next().unwrap();
            before.metadata.last_user_input = Some("new".into());
            let expected_bytes = serde_json::to_vec_pretty(&before).unwrap();
            let receipt = store
                .try_publish_plain_last_input(ID, "new", &lease, |_| true)
                .unwrap()
                .unwrap();
            let published = store.try_read_revisioned_session(ID).unwrap().unwrap();
            assert_eq!(published.revision, before.revision);
            assert_eq!(std::fs::read(target(&store)).unwrap(), expected_bytes);
            assert_eq!(published.metadata.last_user_input.as_deref(), Some("new"));
            let old_directory = identity(&receipt.directory).unwrap();
            drop(lease);
            let root = store.root_path();
            let old_root = dir.path().join("retired");
            std::fs::rename(&root, &old_root).unwrap();
            // Receipt does not retain the old workspace's strong lease.
            let _old_owner = WorkspaceLease::acquire(&old_root).unwrap();
            let _new_owner = WorkspaceLease::acquire(&root).unwrap();
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            std::fs::write(target(&store), b"replacement fixture").unwrap();
            assert_eq!(
                identity(&File::open(old_root.join("sessions")).unwrap()).unwrap(),
                old_directory
            );
            assert_ne!(
                identity(&File::open(root.join("sessions")).unwrap()).unwrap(),
                old_directory
            );
            receipt.finish().unwrap();
            assert_eq!(
                std::fs::read(target(&store)).unwrap(),
                b"replacement fixture"
            );
            assert_eq!(
                MetadataStore::new(&old_root)
                    .read_session(ID)
                    .unwrap()
                    .last_user_input
                    .as_deref(),
                Some("new")
            );
        }
    }
}
