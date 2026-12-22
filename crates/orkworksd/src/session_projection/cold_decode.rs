//! Optional preparation for a cold remembered-session listing. The listing
//! still reads the current bytes under its own fence.
use super::{metadata, AppState, CapacityWorkspace};
use crate::session_archive::PreparedOrganization;
use metadata::session_reader::SessionReader;
use metadata::session_transactions::PreparedSessionRecord;
use std::{collections::HashMap, path::PathBuf, sync::Weak};

#[derive(Default)]
pub(super) struct PreparedHistory {
    reader: Weak<SessionReader>,
    root: PathBuf,
    records: HashMap<String, PreparedSessionRecord>,
    organization: Option<PreparedOrganization>,
}

impl PreparedHistory {
    pub(super) fn len(&self) -> usize {
        self.records.len()
    }

    pub(super) fn matches(&self, workspace: &crate::WorkspaceState) -> bool {
        self.root == workspace.metadata.root_path()
            && self.reader.ptr_eq(&std::sync::Arc::downgrade(
                &workspace.metadata.session_reader(),
            ))
    }

    pub(super) fn take(&mut self, id: &str) -> Option<PreparedSessionRecord> {
        self.records.remove(id)
    }

    pub(super) fn organization_mut(&mut self) -> Option<&mut PreparedOrganization> {
        self.organization.as_mut()
    }
}

#[cfg(unix)]
pub(super) fn prepare(
    state: &AppState,
    expected: Option<&CapacityWorkspace>,
    before_scan: impl FnOnce(),
) -> PreparedHistory {
    let (root, reader, organization_owner, lease) = {
        let guard = state.workspace.lock().unwrap();
        let Some(workspace) = guard
            .as_ref()
            .filter(|workspace| expected.is_some_and(|expected| expected.matches(workspace)))
        else {
            return PreparedHistory::default();
        };
        // This scan opens the record directories by descriptor, not by path.
        if workspace.metadata.session_storage().require_json().is_err() {
            return PreparedHistory::default();
        }
        let Some(lease) = workspace.lease.as_ref() else {
            return PreparedHistory::default();
        };
        (
            workspace.metadata.root_path(),
            std::sync::Arc::downgrade(&workspace.metadata.session_reader()),
            std::sync::Arc::downgrade(&workspace.metadata.organization),
            std::sync::Arc::downgrade(lease),
        )
    };
    {
        let directory_state = state.session_directory_state.lock().unwrap();
        if directory_state.established
            && directory_state.directory.as_deref() == Some(&root.join("sessions"))
        {
            return PreparedHistory::default();
        }
    }
    let Some((directory, organization_directory)) = unix::open_directories(&root, lease) else {
        return PreparedHistory::default();
    };
    let live_ids = state.sessions.lock().unwrap().keys().cloned().collect();
    before_scan();
    PreparedHistory {
        reader,
        root,
        records: unix::prepare_records(directory, &live_ids),
        organization: organization_directory.map(|directory| {
            PreparedOrganization::new(
                organization_owner,
                unix::prepare_organization_records(directory, &live_ids),
            )
        }),
    }
}

#[cfg(not(unix))]
pub(super) fn prepare(
    _state: &AppState,
    _expected: Option<&CapacityWorkspace>,
    _before_scan: impl FnOnce(),
) -> PreparedHistory {
    PreparedHistory::default()
}

#[cfg(unix)]
mod unix {
    use super::PreparedSessionRecord;
    use crate::metadata::STRICT_METADATA_MAX_BYTES;
    use crate::session_archive::{self, PreparedOrganizationRecord};
    use crate::session_projection::SessionFileStamp;
    use crate::workspace_runtime::WorkspaceLease;
    use std::{
        collections::{HashMap, HashSet},
        ffi::CStr,
        fs::{File, OpenOptions},
        io::Read,
        os::{
            fd::{AsRawFd, FromRawFd, IntoRawFd},
            unix::fs::OpenOptionsExt,
        },
        path::Path,
        sync::Weak,
        time::SystemTime,
    };

    const ENTRY_LIMIT: usize = 800;
    const BYTE_LIMIT: usize = 8 * 1024 * 1024;
    const ORGANIZATION_ENTRY_LIMIT: usize = 800;
    const ORGANIZATION_BYTE_LIMIT: usize = 1024 * 1024;

    #[derive(Clone, Copy)]
    enum RecordKind {
        History,
        Organization,
    }
    impl RecordKind {
        fn entry_limit(self) -> usize {
            match self {
                Self::History => ENTRY_LIMIT,
                Self::Organization => ORGANIZATION_ENTRY_LIMIT,
            }
        }
        fn byte_limit(self) -> usize {
            match self {
                Self::History => BYTE_LIMIT,
                Self::Organization => ORGANIZATION_BYTE_LIMIT,
            }
        }
        fn record_limit(self) -> usize {
            match self {
                Self::History => STRICT_METADATA_MAX_BYTES,
                Self::Organization => session_archive::MAX_RECORD_BYTES as usize,
            }
        }
        fn valid_id(self, id: &str) -> bool {
            match self {
                Self::History => !id.is_empty(),
                Self::Organization => session_archive::is_valid_session_id(id),
            }
        }
        #[cfg(test)]
        fn record_read(self, bytes: usize) {
            match self {
                Self::History => super::testing::record_extra_read(bytes),
                Self::Organization => super::testing::record_organization_read(bytes),
            }
        }
        #[cfg(test)]
        fn record_retained(self, bytes: usize) {
            match self {
                Self::History => super::testing::record_retained(bytes),
                Self::Organization => super::testing::record_organization_retained(bytes),
            }
        }
    }

    pub(super) fn open_directories(
        root: &Path,
        lease: Weak<WorkspaceLease>,
    ) -> Option<(File, Option<File>)> {
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(root)
            .ok()?;
        lease.upgrade()?.validate_directory(&root).ok()?;
        let sessions = open_child(root.as_raw_fd(), c"sessions", libc::O_DIRECTORY)?;
        let organization = open_child(root.as_raw_fd(), c"session-state", libc::O_DIRECTORY);
        Some((sessions, organization))
    }

    fn open_child(parent: libc::c_int, name: &CStr, flags: libc::c_int) -> Option<File> {
        // SAFETY: caller owns the directory fd, and the name is a live single leaf.
        let fd = unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        // SAFETY: on success openat returns a fresh, independently owned descriptor.
        (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
    }

    struct DirectoryStream(*mut libc::DIR);

    impl DirectoryStream {
        fn open(directory: File) -> Option<Self> {
            let fd = directory.into_raw_fd();
            // SAFETY: fdopendir consumes the freshly owned fd on success.
            let stream = unsafe { libc::fdopendir(fd) };
            if stream.is_null() {
                // SAFETY: failure did not transfer ownership of fd.
                unsafe { libc::close(fd) };
                return None;
            }
            Some(Self(stream))
        }

        fn next_name(&mut self) -> Option<&CStr> {
            // SAFETY: exclusive access to the live stream.
            let entry = unsafe { libc::readdir(self.0) };
            if entry.is_null() {
                return None;
            }
            // SAFETY: readdir supplies a NUL-terminated name. The record can be
            // shorter than dirent, so use a raw field pointer. The borrow keeps
            // the name valid until the next readdir or closedir.
            Some(unsafe { CStr::from_ptr((&raw const (*entry).d_name).cast()) })
        }
    }

    impl Drop for DirectoryStream {
        fn drop(&mut self) {
            // SAFETY: this stream owns the successful fdopendir result.
            unsafe { libc::closedir(self.0) };
        }
    }

    pub(super) fn prepare_records(
        directory: File,
        live_ids: &HashSet<String>,
    ) -> HashMap<String, PreparedSessionRecord> {
        scan_records(
            directory,
            live_ids,
            RecordKind::History,
            PreparedSessionRecord::decode,
        )
    }

    pub(super) fn prepare_organization_records(
        directory: File,
        live_ids: &HashSet<String>,
    ) -> HashMap<String, PreparedOrganizationRecord> {
        scan_records(
            directory,
            live_ids,
            RecordKind::Organization,
            PreparedOrganizationRecord::decode,
        )
    }

    fn scan_records<R>(
        directory: File,
        live_ids: &HashSet<String>,
        kind: RecordKind,
        decode: impl Fn(Vec<u8>, &str) -> std::io::Result<R>,
    ) -> HashMap<String, R> {
        let mut records = HashMap::new();
        let Some(mut stream) = DirectoryStream::open(directory) else {
            return records;
        };
        // SAFETY: stream owns a live descriptor until closedir.
        let parent = unsafe { libc::dirfd(stream.0) };
        let now = SystemTime::now();
        let mut remaining = kind.byte_limit();
        for _ in 0..kind.entry_limit() {
            if remaining <= 1 {
                break;
            }
            let Some(name) = stream.next_name() else {
                break;
            };
            let Some(id) = name
                .to_str()
                .ok()
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| kind.valid_id(id))
            else {
                continue;
            };
            if live_ids.contains(id) {
                continue;
            }
            if let Some(record) =
                prepare_record(parent, name, id, now, &mut remaining, kind, &decode)
            {
                records.insert(id.to_owned(), record);
            }
        }
        records
    }

    fn prepare_record<R>(
        parent: libc::c_int,
        name: &CStr,
        id: &str,
        now: SystemTime,
        remaining: &mut usize,
        kind: RecordKind,
        decode: &impl Fn(Vec<u8>, &str) -> std::io::Result<R>,
    ) -> Option<R> {
        let file = open_child(parent, name, 0)?;
        let before = file.metadata().ok()?;
        let limit = kind.record_limit().min(*remaining - 1);
        if !SessionFileStamp::is_cache_eligible(&before, now) || before.len() > limit as u64 {
            return None;
        }
        let bytes = read_within_budget(&file, limit, remaining, kind)?;
        let after = file.metadata().ok()?;
        if SessionFileStamp::from_metadata(&before) != SessionFileStamp::from_metadata(&after) {
            return None;
        }
        #[cfg(test)]
        let bytes_len = bytes.len();
        let record = decode(bytes, id).ok()?;
        #[cfg(test)]
        kind.record_retained(bytes_len);
        Some(record)
    }

    fn read_within_budget(
        reader: impl Read,
        limit: usize,
        remaining: &mut usize,
        _kind: RecordKind,
    ) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let result = reader.take(limit as u64 + 1).read_to_end(&mut bytes);
        *remaining -= bytes.len();
        #[cfg(test)]
        _kind.record_read(bytes.len());
        result.ok()?;
        (bytes.len() <= limit).then_some(bytes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::test_support::test_session_metadata;
        use std::{fs, os::unix::ffi::OsStrExt, time::Duration};

        fn bytes(path: &Path, id: &str) -> Vec<u8> {
            serde_json::to_vec(&test_session_metadata(
                id,
                "Remembered",
                path.to_str().unwrap(),
                "ended",
                "2026-11-30T10:00:00Z",
                "2026-11-30T10:00:00Z",
            ))
            .unwrap()
        }

        fn age(path: &Path) {
            File::open(path)
                .unwrap()
                .set_times(
                    fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)),
                )
                .unwrap();
        }

        #[test]
        fn preparation_skips_links_fifos_young_and_oversized_entries() {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let active = root.join("live.json");
            fs::write(&active, bytes(root, "live")).unwrap();
            age(&active);
            let aged = root.join("aged.json");
            let aged_bytes = bytes(root, "aged");
            fs::write(&aged, &aged_bytes).unwrap();
            age(&aged);
            fs::write(root.join("young.json"), bytes(root, "young")).unwrap();
            fs::write(
                root.join("large.json"),
                vec![b'x'; STRICT_METADATA_MAX_BYTES + 1],
            )
            .unwrap();
            age(&root.join("large.json"));
            std::os::unix::fs::symlink(&aged, root.join("link.json")).unwrap();
            let fifo =
                std::ffi::CString::new(root.join("pipe.json").as_os_str().as_bytes()).unwrap();
            // SAFETY: the temporary directory belongs to this test and fifo is a live C path.
            assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
            let invalid = root.join("invalid.json");
            fs::write(&invalid, b"{").unwrap();
            age(&invalid);

            let records = prepare_records(
                File::open(root).unwrap(),
                &HashSet::from([String::from("live")]),
            );
            assert_eq!(records.len(), 1);
            assert!(records.contains_key("aged"));
            assert_eq!(
                super::super::testing::take_reads(),
                (2, aged_bytes.len() + 1, aged_bytes.len())
            );
        }

        #[test]
        fn organization_preparation_skips_ineligible_files_and_retains_independent_limits() {
            use crate::session_archive::{OrganizationStore, SessionState};
            let dir = tempfile::tempdir().unwrap();
            let store = OrganizationStore::new(dir.path());
            for id in ["aged", "young", "live"] {
                store
                    .write_at(
                        id,
                        "2026-11-30T10:00:00Z",
                        SessionState::Archived,
                        "2026-12-01T00:00:00Z",
                    )
                    .unwrap();
            }
            let root = dir.path().join("session-state");
            let aged = root.join("aged.json");
            age(&aged);
            age(&root.join("live.json"));
            std::os::unix::fs::symlink(&aged, root.join("link.json")).unwrap();
            fs::create_dir(root.join("directory.json")).unwrap();
            let invalid = root.join("invalid.json");
            fs::write(&invalid, b"{").unwrap();
            age(&invalid);
            let oversized = root.join("oversized.json");
            fs::write(
                &oversized,
                vec![b' '; session_archive::MAX_RECORD_BYTES as usize + 1],
            )
            .unwrap();
            age(&oversized);
            let records = prepare_organization_records(
                File::open(&root).unwrap(),
                &HashSet::from([String::from("live")]),
            );
            assert_eq!(records.len(), 1);
            assert!(records.contains_key("aged"));
            let bytes = fs::metadata(&aged).unwrap().len() as usize;
            assert_eq!(
                super::super::testing::take_organization_reads(),
                (2, bytes + 1, bytes)
            );
            assert_eq!(super::super::testing::take_reads(), (0, 0, 0));
            let cap_dir = tempfile::tempdir().unwrap();
            let size = session_archive::MAX_RECORD_BYTES as usize;
            let max_reads = (ORGANIZATION_BYTE_LIMIT - 1) / size;
            for i in 0..max_reads + 3 {
                let path = cap_dir.path().join(format!("record-{i}.json"));
                fs::write(&path, vec![b' '; size]).unwrap();
                age(&path);
            }
            assert!(prepare_organization_records(
                File::open(cap_dir.path()).unwrap(),
                &HashSet::new()
            )
            .is_empty());
            assert_eq!(
                super::super::testing::take_organization_reads(),
                (max_reads, max_reads * size, 0)
            );
            let entry_dir = tempfile::tempdir().unwrap();
            for i in 0..ORGANIZATION_ENTRY_LIMIT + 5 {
                let path = entry_dir.path().join(format!("record-{i}.json"));
                fs::write(&path, b"{").unwrap();
                age(&path);
            }
            assert!(prepare_organization_records(
                File::open(entry_dir.path()).unwrap(),
                &HashSet::new()
            )
            .is_empty());
            let (reads, total, retained) = super::super::testing::take_organization_reads();
            assert!((ORGANIZATION_ENTRY_LIMIT - 2..=ORGANIZATION_ENTRY_LIMIT).contains(&reads));
            assert_eq!(total, reads);
            assert_eq!(retained, 0);
            let mut remaining = 5;
            let mut data = &b"abcdef"[..];
            assert!(read_within_budget(
                &mut data,
                remaining - 1,
                &mut remaining,
                RecordKind::Organization
            )
            .is_none());
            assert_eq!(remaining, 0);
            assert_eq!(super::super::testing::take_organization_reads(), (1, 5, 0));
        }

        #[test]
        fn preparation_bounds_directory_entries_and_preflights_remaining_bytes() {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let sample = bytes(root, "sample");
            let record = root.join("sample.json");
            fs::write(&record, &sample).unwrap();
            age(&record);
            let directory = File::open(root).unwrap();
            let mut remaining = sample.len();
            assert!(prepare_record(
                directory.as_raw_fd(),
                c"sample.json",
                "sample",
                SystemTime::now(),
                &mut remaining,
                RecordKind::History,
                &PreparedSessionRecord::decode
            )
            .is_none());
            assert_eq!(remaining, sample.len());
            remaining += 1;
            assert!(prepare_record(
                directory.as_raw_fd(),
                c"sample.json",
                "sample",
                SystemTime::now(),
                &mut remaining,
                RecordKind::History,
                &PreparedSessionRecord::decode
            )
            .is_some());
            assert_eq!(remaining, 1);
            super::super::testing::take_reads();

            for i in 0..ENTRY_LIMIT + 5 {
                let id = format!("row-{i}");
                let path = root.join(format!("{id}.json"));
                fs::write(&path, bytes(root, &id)).unwrap();
                age(&path);
            }
            let records = prepare_records(directory, &HashSet::new());
            assert!((ENTRY_LIMIT - 2..=ENTRY_LIMIT).contains(&records.len()));
            let (reads, total, retained) = super::super::testing::take_reads();
            assert_eq!(reads, records.len());
            assert_eq!(total, retained);
            assert!(total <= BYTE_LIMIT);
        }

        #[test]
        fn preparation_charges_malformed_records_to_the_aggregate_byte_limit() {
            let dir = tempfile::tempdir().unwrap();
            let size = STRICT_METADATA_MAX_BYTES;
            let invalid = vec![b'x'; size];
            let max_reads = (BYTE_LIMIT - 1) / size;
            for i in 0..max_reads + 2 {
                let path = dir.path().join(format!("invalid-{i}.json"));
                fs::write(&path, &invalid).unwrap();
                age(&path);
            }

            let records = prepare_records(File::open(dir.path()).unwrap(), &HashSet::new());
            assert!(records.is_empty());
            assert_eq!(
                super::super::testing::take_reads(),
                (max_reads, max_reads * size, 0)
            );
        }

        #[test]
        fn oversized_read_charges_the_detection_byte_to_the_budget() {
            let mut remaining = 5;
            let mut data = &b"abcdef"[..];
            assert!(read_within_budget(
                &mut data,
                remaining - 1,
                &mut remaining,
                RecordKind::History
            )
            .is_none());
            assert_eq!(remaining, 0);
            assert_eq!(data, b"f");
            assert_eq!(super::super::testing::take_reads(), (1, 5, 0));
        }
    }
}

#[cfg(all(test, unix))]
pub(super) mod testing {
    pub(crate) use crate::metadata::session_transactions::take_prepared_read_reuses as take_reuses;

    thread_local! {
        static RETAINED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static EXTRA_READS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
        static ORG_READS: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
    }

    pub(super) fn record_extra_read(bytes: usize) {
        EXTRA_READS.with(|counts| {
            let (reads, total_bytes) = counts.get();
            counts.set((reads + 1, total_bytes + bytes));
        });
    }

    pub(super) fn record_retained(bytes: usize) {
        RETAINED.with(|retained| retained.set(retained.get() + bytes));
    }

    pub(super) fn record_organization_read(bytes: usize) {
        ORG_READS.with(|counts| {
            let (reads, total, retained) = counts.get();
            counts.set((reads + 1, total + bytes, retained));
        });
    }

    pub(super) fn record_organization_retained(bytes: usize) {
        ORG_READS.with(|counts| {
            let (reads, total, retained) = counts.get();
            counts.set((reads, total, retained + bytes));
        });
    }

    pub(crate) fn take_organization_reads() -> (usize, usize, usize) {
        ORG_READS.with(|counts| counts.replace((0, 0, 0)))
    }

    pub(crate) fn take_reads() -> (usize, usize, usize) {
        let (reads, bytes) = EXTRA_READS.with(|counts| counts.replace((0, 0)));
        (reads, bytes, RETAINED.with(|retained| retained.replace(0)))
    }
}
