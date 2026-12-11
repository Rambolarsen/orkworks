//! Non-mutating, bounded optimistic capture against the recommendation owner epoch.
use super::super::RecommendationStore;
use crate::taskmaster::brain_analysis_store::BrainAnalysisFile;
use crate::workspace_runtime::WorkspaceLease;
use std::{collections::HashSet, path::Path, time::Instant};

impl RecommendationStore {
    pub(crate) fn retention_preview_epoch(&self) -> Option<u64> {
        self.owner.preview_epoch()
    }

    pub(crate) fn capture_retention_preview(
        &self,
        root: &Path,
        lease: &WorkspaceLease,
        workspace_id: &str,
        deadline: Instant,
        current: impl FnOnce() -> bool,
    ) -> Result<(BrainAnalysisFile, HashSet<String>), ()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            capture::capture(self, root, lease, workspace_id, deadline, current).map_err(|_| ())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (root, lease, workspace_id, deadline, current);
            Err(())
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod capture {
    use super::super::super::{
        recommendation_filename, validate_graph_records, validate_recommendation,
    };
    use super::*;
    use crate::taskmaster::Recommendation;
    use serde::{de::DeserializeOwned, Serialize};
    use std::{
        collections::BTreeMap,
        ffi::{OsStr, OsString},
        fs::{self, File},
        io::{self, Read},
        time::SystemTime,
    };
    const ENTRIES: usize = 1_024;
    const RECORD_BYTES: usize = 1024 * 1024;
    const REPORT_BYTES: usize = 8 * RECORD_BYTES;
    const TOTAL_BYTES: usize = 32 * RECORD_BYTES;

    fn unavailable() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "retention preview capture unavailable",
        )
    }
    struct Budget {
        deadline: Instant,
        entries: usize,
        bytes: usize,
    }
    impl Budget {
        fn check(&self) -> io::Result<()> {
            if Instant::now() >= self.deadline {
                Err(unavailable())
            } else {
                Ok(())
            }
        }
        fn read(&mut self, size: usize) -> io::Result<()> {
            self.check()?;
            self.bytes = self.bytes.checked_sub(size).ok_or_else(unavailable)?;
            Ok(())
        }
        fn names(&mut self, dir: &File) -> io::Result<Vec<OsString>> {
            self.check()?;
            let names = platform::names(dir, self.entries, || self.check())?;
            self.entries = self
                .entries
                .checked_sub(names.len())
                .ok_or_else(unavailable)?;
            self.check()?;
            Ok(names)
        }
    }
    #[derive(PartialEq, Eq)]
    struct Stamp {
        identity: (u64, u64),
        len: u64,
        modified: SystemTime,
    }
    fn stamp(file: &File) -> io::Result<Stamp> {
        platform::verify_leaf(file)?;
        let m = file.metadata()?;
        Ok(Stamp {
            identity: platform::identity(file)?,
            len: m.len(),
            modified: m.modified()?,
        })
    }
    #[derive(PartialEq, Eq)]
    struct Record {
        stamp: Stamp,
        bytes: Vec<u8>,
    }
    fn read_leaf(
        parent: &File,
        name: &OsStr,
        limit: usize,
        budget: &mut Budget,
    ) -> io::Result<Option<Record>> {
        budget.check()?;
        let mut file = match platform::child(parent, name, false) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let before = stamp(&file)?;
        let len = usize::try_from(before.len)
            .ok()
            .filter(|n| *n <= limit)
            .ok_or_else(unavailable)?;
        budget.read(len)?;
        let mut bytes = Vec::with_capacity(len);
        (&mut file).take(before.len).read_to_end(&mut bytes)?;
        budget.check()?;
        if bytes.len() != len || stamp(&file)? != before {
            return Err(unavailable());
        }
        Ok(Some(Record {
            stamp: before,
            bytes,
        }))
    }
    fn no_cutover(root: &platform::Root, budget: &Budget) -> io::Result<()> {
        budget.check()?;
        for name in ["format.json", "session-store"] {
            if platform::entry_exists(root, OsStr::new(name))? {
                return Err(unavailable());
            }
        }
        Ok(())
    }
    struct Inventory {
        records: BTreeMap<OsString, Record>,
        journal: Option<(u64, u64)>,
    }
    impl PartialEq for Inventory {
        fn eq(&self, other: &Self) -> bool {
            self.records == other.records && self.journal == other.journal
        }
    }
    fn inventory(dir: &File, budget: &mut Budget) -> io::Result<Inventory> {
        let mut records = BTreeMap::new();
        let mut journal = None;
        for name in budget.names(dir)? {
            budget.check()?;
            if name == OsStr::new(".rollup-transactions") {
                let bound = platform::child(dir, &name, true)?;
                if !budget.names(&bound)?.is_empty() {
                    return Err(unavailable());
                }
                journal = Some(platform::identity(&bound)?);
                continue;
            }
            if Path::new(&name).extension() != Some(OsStr::new("json")) {
                return Err(unavailable());
            }
            let record = read_leaf(dir, &name, RECORD_BYTES, budget)?.ok_or_else(unavailable)?;
            if records.insert(name, record).is_some() {
                return Err(unavailable());
            }
        }
        Ok(Inventory { records, journal })
    }
    // Strict parsing rejects duplicate keys. Require the complete current
    // producer representation; missing/defaulted inventory or unknown fields
    // cannot establish complete recommendation custody.
    fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8], limit: usize) -> io::Result<T> {
        let value: serde_json::Value = crate::harness::definition::parse_strict_json(bytes, limit)
            .map_err(|_| unavailable())?;
        let parsed: T = serde_json::from_value(value.clone()).map_err(|_| unavailable())?;
        if value != serde_json::to_value(&parsed).map_err(|_| unavailable())? {
            return Err(unavailable());
        }
        Ok(parsed)
    }
    pub(super) fn capture(
        store: &RecommendationStore,
        root: &Path,
        lease: &WorkspaceLease,
        workspace_id: &str,
        deadline: Instant,
        current: impl FnOnce() -> bool,
    ) -> io::Result<(BrainAnalysisFile, HashSet<String>)> {
        // Observe the idle epoch without claiming BUSY. A legitimate owner
        // operation (including recovery or publication) invalidates the result.
        let epoch = store.retention_preview_epoch().ok_or_else(unavailable)?;
        read_inventory(store, root, lease, workspace_id, deadline, || {
            current() && store.retention_preview_epoch() == Some(epoch)
        })
    }

    // A synthetic witness, not expiry admission: a process-local graph owner
    // does not fence report writers, other processes, or workspace lifecycle.
    #[cfg(test)]
    pub(super) fn capture_under_owner(
        store: &RecommendationStore,
        root: &Path,
        lease: &WorkspaceLease,
        workspace_id: &str,
        deadline: Instant,
        current: impl FnOnce() -> bool,
    ) -> io::Result<(BrainAnalysisFile, HashSet<String>)> {
        let _operation = store.try_operation().map_err(|_| unavailable())?;
        read_inventory(store, root, lease, workspace_id, deadline, current)
    }

    fn read_inventory(
        store: &RecommendationStore,
        root: &Path,
        lease: &WorkspaceLease,
        workspace_id: &str,
        deadline: Instant,
        current: impl FnOnce() -> bool,
    ) -> io::Result<(BrainAnalysisFile, HashSet<String>)> {
        let mut budget = Budget {
            deadline,
            entries: ENTRIES,
            bytes: TOTAL_BYTES,
        };
        budget.check()?;
        let expected = store.dir.parent().ok_or_else(unavailable)?;
        if fs::canonicalize(root)? != expected {
            return Err(unavailable());
        }
        let anchor = platform::Root::open(expected, lease)?;
        no_cutover(&anchor, &budget)?;
        let records = platform::child(anchor.file(), OsStr::new("recommendations"), true)?;
        let records_id = platform::identity(&records)?;
        let first_report = read_leaf(
            anchor.file(),
            OsStr::new("brain-analysis.json"),
            REPORT_BYTES,
            &mut budget,
        )?;
        let first = inventory(&records, &mut budget)?;
        let mut typed = Vec::with_capacity(first.records.len());
        let mut pins = HashSet::new();
        for (name, leaf) in &first.records {
            budget.check()?;
            let rec: Recommendation = decode(&leaf.bytes, RECORD_BYTES)?;
            validate_recommendation(&rec).map_err(|_| unavailable())?;
            if rec.workspace_id != workspace_id
                || *name != OsStr::new(&recommendation_filename(&rec.id))
            {
                return Err(unavailable());
            }
            if let Some(meta) = rec.brain_analysis.as_ref() {
                pins.insert(meta.snapshot_id.clone());
            }
            typed.push(rec);
        }
        validate_graph_records(&typed).map_err(|_| unavailable())?;
        let report = match &first_report {
            Some(record) => decode(&record.bytes, REPORT_BYTES)?,
            None => BrainAnalysisFile::default(),
        };
        budget.check()?;
        // Independent exact reread catches identity/content replacement and
        // incomplete enumeration; all rereads share the original budget.
        if inventory(&records, &mut budget)? != first
            || read_leaf(
                anchor.file(),
                OsStr::new("brain-analysis.json"),
                REPORT_BYTES,
                &mut budget,
            )? != first_report
        {
            return Err(unavailable());
        }
        if platform::identity(&platform::child(
            anchor.file(),
            OsStr::new("recommendations"),
            true,
        )?)? != records_id
        {
            return Err(unavailable());
        }
        no_cutover(&anchor, &budget)?;
        budget.check()?;
        anchor.revalidate(expected, lease)?;
        budget.check()?;
        if fs::canonicalize(root)? != expected || !current() {
            return Err(unavailable());
        }
        budget.check()?;
        Ok((report, pins))
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    mod platform {
        use super::*;
        use crate::taskmaster::store::deletion_journal::unix;
        use std::{
            ffi::CString,
            os::fd::AsRawFd,
            os::unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        };
        pub(super) struct Root {
            file: File,
        }
        impl Root {
            pub(super) fn open(path: &Path, lease: &WorkspaceLease) -> io::Result<Self> {
                let file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(path)?;
                lease.validate_directory(&file)?;
                let lock = child(&file, OsStr::new(".sidecar.lock"), false)?;
                verify_leaf(&lock)?;
                Ok(Self { file })
            }
            pub(super) fn file(&self) -> &File {
                &self.file
            }
            pub(super) fn revalidate(&self, path: &Path, lease: &WorkspaceLease) -> io::Result<()> {
                let fresh = Self::open(path, lease)?;
                lease.validate_directory(&self.file)?;
                if identity(&fresh.file)? != identity(&self.file)? {
                    return Err(unavailable());
                }
                Ok(())
            }
        }
        fn c_name(name: &OsStr) -> io::Result<CString> {
            CString::new(name.as_bytes()).map_err(|_| unavailable())
        }
        pub(super) fn child(parent: &File, name: &OsStr, directory: bool) -> io::Result<File> {
            let name = c_name(name)?;
            if directory {
                return unix::open(parent, &name, true);
            }
            // Check regular type before open; a special node is not a record.
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            // SAFETY: live parent FD, single C basename and valid stat output.
            if unsafe {
                libc::fstatat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: successful fstatat initialized stat.
            let stat = unsafe { stat.assume_init() };
            if stat.st_mode & libc::S_IFMT != libc::S_IFREG || stat.st_nlink != 1 {
                return Err(unavailable());
            }
            let file = unix::open(parent, &name, false)?;
            verify_leaf(&file)?;
            if identity(&file)? != (stat.st_dev as u64, stat.st_ino as u64) {
                return Err(unavailable());
            }
            Ok(file)
        }
        pub(super) fn identity(file: &File) -> io::Result<(u64, u64)> {
            unix::identity(file)
        }
        pub(super) fn entry_exists(root: &Root, name: &OsStr) -> io::Result<bool> {
            Ok(unix::entry(root.file(), &c_name(name)?)?.is_some())
        }
        pub(super) fn verify_leaf(file: &File) -> io::Result<()> {
            let m = file.metadata()?;
            if !m.is_file() || m.nlink() != 1 {
                return Err(unavailable());
            }
            Ok(())
        }
        pub(super) fn names(
            dir: &File,
            limit: usize,
            check: impl FnMut() -> io::Result<()>,
        ) -> io::Result<Vec<OsString>> {
            Ok(unix::names_bounded(dir, limit, check)?
                .into_iter()
                .map(|v| OsStr::from_bytes(v.as_bytes()).to_os_string())
                .collect())
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use crate::taskmaster::BrainAnalysisRecommendationMeta;
    use std::{fs, time::Duration};

    fn fixture() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        WorkspaceLease,
        RecommendationStore,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let lease = WorkspaceLease::acquire(&root).unwrap();
        let store = RecommendationStore::open(root.clone()).unwrap();
        (temp, root, lease, store)
    }
    fn capture(
        store: &RecommendationStore,
        root: &Path,
        lease: &WorkspaceLease,
    ) -> Result<(BrainAnalysisFile, HashSet<String>), ()> {
        store.capture_retention_preview(
            root,
            lease,
            "workspace",
            Instant::now() + Duration::from_secs(5),
            || true,
        )
    }
    // Synthetic witness only: scope the actual recommendation owner through
    // capture, never route a production preview through this reservation.
    fn capture_under_owner(
        store: &RecommendationStore,
        root: &Path,
        lease: &WorkspaceLease,
        current: impl FnOnce() -> bool,
    ) -> Result<(BrainAnalysisFile, HashSet<String>), ()> {
        super::capture::capture_under_owner(
            store,
            root,
            lease,
            "workspace",
            Instant::now() + Duration::from_secs(5),
            current,
        )
        .map_err(|_| ())
    }

    #[test]
    fn retention_preview_reserved_reader_keeps_real_owner_and_exact_inventory() {
        use crate::taskmaster::{brain_analysis_store::BrainAnalysisSnapshot, store::StoreError};
        let (_temp, root, lease, store) = fixture();
        let id = format!("brain-snapshot-{}", uuid::Uuid::new_v4());
        let next_id = format!("brain-snapshot-{}", uuid::Uuid::new_v4());
        let mut rec = super::super::super::tests::recommendation("fixture", "session-1");
        rec.workspace_id = "workspace".into();
        rec.brain_analysis = Some(BrainAnalysisRecommendationMeta {
            snapshot_id: id.clone(),
            git_head: None,
            concept_ids: vec!["verification".into()],
            verification_hint: None,
        });
        store.put(&rec).unwrap();
        let mut changed = rec.clone();
        changed.brain_analysis.as_mut().unwrap().snapshot_id = next_id.clone();
        let report = BrainAnalysisFile {
            snapshots: vec![BrainAnalysisSnapshot {
                id: id.clone(),
                started_at: "2026-01-01T00:00:00Z".into(),
                completed_at: "2026-01-01T00:01:00Z".into(),
                provider: "codex".into(),
                model: "synthetic".into(),
                reasoning_effort: None,
                git_head: None,
                bundle_version: "fixture".into(),
                summary: "synthetic report".into(),
                concepts: vec![],
                coverage: 0,
                overall_score: None,
                recommendation_ids: vec![rec.id.clone()],
            }],
            ..BrainAnalysisFile::default()
        };
        let report_path = root.join("brain-analysis.json");
        let report_bytes = serde_json::to_vec_pretty(&report).unwrap();
        fs::write(&report_path, &report_bytes).unwrap();
        let rec_path = root.join("recommendations/fixture.json");
        let rec_bytes = fs::read(&rec_path).unwrap();
        let expected = (report, HashSet::from([id]));
        assert_eq!(capture(&store, &root, &lease).unwrap(), expected);

        let competing = store.clone();
        let (held_report, held_pins) = capture_under_owner(&store, &root, &lease, || {
            assert!(matches!(competing.put(&changed), Err(StoreError::Busy)));
            assert!(capture(&competing, &root, &lease).is_err());
            true
        })
        .expect("strict reader must accept the explicitly held owner in this synthetic witness");
        assert_eq!((held_report, held_pins), expected);
        assert_eq!(fs::read(&report_path).unwrap(), report_bytes);
        assert_eq!(fs::read(&rec_path).unwrap(), rec_bytes);

        competing.put(&changed).unwrap();
        assert_ne!(fs::read(rec_path).unwrap(), rec_bytes);
        assert_eq!(
            capture(&store, &root, &lease).unwrap().1,
            HashSet::from([next_id])
        );
        assert_eq!(fs::read(report_path).unwrap(), report_bytes);
    }

    #[test]
    fn retention_preview_reserved_reader_refusals_release_owner_without_recovery() {
        let (_temp, root, lease, store) = fixture();
        let (_other, _other_root, other_lease, _) = fixture();
        let report_path = root.join("brain-analysis.json");
        assert!(capture(&store, &root, &lease).is_ok());
        assert!(capture_under_owner(&store, &root, &other_lease, || true).is_err());
        drop(store.try_operation().unwrap());
        let mut checked_current = false;
        assert!(capture_under_owner(&store, &root, &lease, || {
            checked_current = true;
            false
        })
        .is_err());
        assert!(checked_current);
        drop(store.try_operation().unwrap());
        let operation = store.try_operation().unwrap();
        assert!(
            capture_under_owner(&store, &root, &lease, || panic!("busy owner admitted")).is_err()
        );
        drop(operation);
        assert!(capture(&store, &root, &lease).is_ok());
        let journal = root.join("recommendations/.rollup-transactions");
        fs::create_dir(&journal).unwrap();
        let pending = journal.join("pending");
        fs::write(&pending, b"unsettled synthetic journal").unwrap();
        assert!(capture_under_owner(&store, &root, &lease, || true).is_err());
        drop(store.try_operation().unwrap());
        assert_eq!(fs::read(&pending).unwrap(), b"unsettled synthetic journal");
        assert_eq!(fs::read_dir(&journal).unwrap().count(), 1);
        assert!(!report_path.exists());
    }

    #[test]
    fn retention_preview_capture_reads_complete_refs_and_preserves_store_bytes() {
        let (_temp, root, lease, store) = fixture();
        let id = format!("brain-snapshot-{}", uuid::Uuid::new_v4());
        let mut rec = super::super::super::tests::recommendation("fixture", "session-1");
        rec.workspace_id = "workspace".into();
        rec.brain_analysis = Some(BrainAnalysisRecommendationMeta {
            snapshot_id: id.clone(),
            git_head: None,
            concept_ids: vec!["verification".into()],
            verification_hint: None,
        });
        store.put(&rec).unwrap();
        let report = serde_json::to_vec_pretty(&BrainAnalysisFile::default()).unwrap();
        let report_path = root.join("brain-analysis.json");
        fs::write(&report_path, &report).unwrap();
        let rec_path = root.join("recommendations/fixture.json");
        let rec_bytes = fs::read(&rec_path).unwrap();
        let (file, pins) = capture(&store, &root, &lease).unwrap();
        assert!(file.snapshots.is_empty());
        assert_eq!(pins, HashSet::from([id]));
        assert_eq!(fs::read(report_path).unwrap(), report);
        assert_eq!(fs::read(rec_path).unwrap(), rec_bytes);
    }
    #[test]
    fn retention_preview_capture_absence_and_mutating_recovery_are_distinct() {
        let (_temp, root, lease, store) = fixture();
        assert!(capture(&store, &root, &lease)
            .unwrap()
            .0
            .snapshots
            .is_empty());
        assert!(!root.join("brain-analysis.json").exists());
        let j = root.join("recommendations/.rollup-transactions");
        fs::create_dir(&j).unwrap();
        fs::write(j.join("pending"), b"do not recover").unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        assert_eq!(fs::read(j.join("pending")).unwrap(), b"do not recover");
    }
    #[test]
    fn retention_preview_capture_refuses_cutover_malformed_and_stale_owner() {
        let (_temp, root, lease, store) = fixture();
        let report = root.join("brain-analysis.json");
        fs::write(&report, b"{\"formatVersion\":1,\"formatVersion\":1}").unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        fs::remove_file(&report).unwrap();
        fs::write(root.join("format.json"), b"marker").unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        assert!(root.join("format.json").exists());
        fs::remove_file(root.join("format.json")).unwrap();
        assert!(store
            .capture_retention_preview(
                &root,
                &lease,
                "workspace",
                Instant::now() + Duration::from_secs(5),
                || false
            )
            .is_err());
        assert!(store
            .capture_retention_preview(&root, &lease, "workspace", Instant::now(), || true)
            .is_err());
    }
    #[test]
    fn retention_preview_capture_does_not_block_owner_and_rejects_epoch_change() {
        let (_temp, root, lease, store) = fixture();
        let mut rec = super::super::super::tests::recommendation("fixture", "session-1");
        rec.workspace_id = "workspace".into();
        assert!(store
            .capture_retention_preview(
                &root,
                &lease,
                "workspace",
                Instant::now() + Duration::from_secs(5),
                || {
                    // A regular mutation must succeed, not fail with Busy.
                    store.put(&rec).unwrap();
                    true
                }
            )
            .is_err());
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(capture(&store, &root, &lease).is_ok());
    }
    #[test]
    fn retention_preview_capture_rejects_missing_inventory_and_oversize() {
        let (_temp, root, lease, store) = fixture();
        let report = root.join("brain-analysis.json");
        fs::write(&report, br#"{"formatVersion":1}"#).unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        let leaf = fs::File::create(&report).unwrap();
        leaf.set_len(8 * 1024 * 1024 + 1).unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        assert_eq!(leaf.metadata().unwrap().len(), 8 * 1024 * 1024 + 1);
    }
    #[cfg(unix)]
    #[test]
    fn retention_preview_capture_rejects_report_symlink_and_hardlink() {
        let (_temp, root, lease, store) = fixture();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("report");
        let bytes = serde_json::to_vec(&BrainAnalysisFile::default()).unwrap();
        fs::write(&victim, &bytes).unwrap();
        let report = root.join("brain-analysis.json");
        std::os::unix::fs::symlink(&victim, &report).unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        fs::remove_file(&report).unwrap();
        fs::hard_link(&victim, &report).unwrap();
        assert!(capture(&store, &root, &lease).is_err());
        assert_eq!(fs::read(victim).unwrap(), bytes);
    }
}

// Qualification only: never enables the Windows production preview. Observe
// the real graph writer with the candidate's permissive read handle held;
// a blocked outcome is evidence against enabling it, not a passing product gate.
#[cfg(all(test, windows, target_arch = "x86_64"))]
mod windows_qualification_probe {
    use super::*;
    use crate::taskmaster::store::{
        transaction_staged_path, RollupTransactionManifest, StoreError, ROLLUP_TRANSACTION_DIR,
        ROLLUP_TRANSACTION_MANIFEST,
    };
    use crate::windows_fs as native;
    use std::{collections::BTreeMap, ffi::OsStr, fs, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    #[test]
    fn windows_retention_preview_graph_writer_sharing_witness() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        // Qualify the disposable test volume, then release the legacy anchor:
        // its restrictive sharing must not confound the candidate witness.
        drop(native::Anchor::open(&root).expect("native fixed NTFS test volume"));
        let _lease = WorkspaceLease::acquire(&root).unwrap();
        let store = RecommendationStore::open(root).unwrap();
        let original = super::super::super::tests::recommendation("preview-fixture", "session-1");
        store.put(&original).unwrap();
        let (_, hashes) = store.list_with_hashes().unwrap();
        let mut control = original.clone();
        control.updated_at = "2026-08-21T12:00:00Z".into();
        let expected = BTreeMap::from([(control.id.clone(), Some(hashes[&control.id].clone()))]);
        store
            .apply_recommendation_graph_transaction(&expected, &[control.clone()])
            .expect("same graph writer must succeed without reader");
        assert_eq!(store.get(&control.id).unwrap(), Some(control.clone()));

        let (_, hashes) = store.list_with_hashes().unwrap();
        let mut next = control.clone();
        next.updated_at = "2026-08-22T12:00:00Z".into();
        let expected = BTreeMap::from([(next.id.clone(), Some(hashes[&next.id].clone()))]);
        let sharing = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let parent = fs::OpenOptions::new()
            .read(true)
            .share_mode(sharing)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&store.dir)
            .unwrap();
        native::verify_kind(&parent, true).unwrap();
        let name = OsStr::new("preview-fixture.json");
        let target = store.dir.join(name);
        let reader =
            native::child_inherited(&parent, name, false, FILE_GENERIC_READ, false, sharing)
                .unwrap();
        native::verify_kind(&reader, false).unwrap();
        let before = native::file_identity(&reader).unwrap();
        let journal = store.dir.join(ROLLUP_TRANSACTION_DIR);
        // Do not release the reader until the actual writer returns. The
        // no-reader control proves this is a functioning writer and fixture.
        let outcome = store.apply_recommendation_graph_transaction(&expected, &[next.clone()]);
        let receipt = match outcome {
            Ok(()) => {
                let observed: crate::taskmaster::Recommendation =
                    serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
                assert_eq!(
                    observed, next,
                    "writer output visible before reader release"
                );
                "passed".to_owned()
            }
            Err(StoreError::Io(error)) => {
                let code = error.raw_os_error().expect("native writer error code");
                // Require committed intent, not an unrelated failure in input
                // validation, preflight, staging or graph construction.
                let transaction = fs::read_dir(&journal)
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                assert_eq!(transaction.len(), 1);
                let transaction = transaction[0].path();
                let manifest: RollupTransactionManifest = serde_json::from_slice(
                    &fs::read(transaction.join(ROLLUP_TRANSACTION_MANIFEST)).unwrap(),
                )
                .unwrap();
                assert!(manifest.committed);
                assert_eq!(manifest.entries.len(), 1);
                let entry = &manifest.entries[0];
                let staged = transaction_staged_path(&next.id);
                assert_eq!(entry.id, next.id);
                assert_eq!(entry.target, "preview-fixture.json");
                assert_eq!(entry.staged.as_deref(), Some(staged.as_str()));
                assert_eq!(
                    fs::read(transaction.join(staged)).unwrap(),
                    serde_json::to_vec_pretty(&next).unwrap()
                );
                assert_eq!(
                    fs::read(&target).unwrap(),
                    serde_json::to_vec_pretty(&control).unwrap()
                );
                assert_eq!(native::file_identity(&reader).unwrap(), before);
                format!("blocked-{code}")
            }
            Err(other) => panic!("unexpected graph writer witness result: {other:?}"),
        };
        drop(reader);
        drop(parent);
        // The ordinary owner, not the preview or witness, handles its own
        // recovery on the synthetic store after the reader closes.
        assert_eq!(store.get(&next.id).unwrap(), Some(next));
        assert!(
            matches!(fs::symlink_metadata(journal), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        );
        println!("WINDOWS_RETENTION_PREVIEW_GRAPH_PROBE={receipt}");
    }
}
