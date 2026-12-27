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
    use crate::held_dir::{identity, HeldDir, Identity};
    use crate::taskmaster::Recommendation;
    use serde::{de::DeserializeOwned, Serialize};
    use std::{
        collections::BTreeMap,
        ffi::OsStr,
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
        fn names(&mut self, dir: &HeldDir) -> io::Result<Vec<String>> {
            self.check()?;
            let names = dir.names(self.entries, || self.check())?;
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
        identity: Identity,
        len: u64,
        modified: SystemTime,
    }
    fn stamp(file: &File) -> io::Result<Stamp> {
        let m = file.metadata()?;
        Ok(Stamp {
            identity: identity(file)?,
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
        parent: &HeldDir,
        name: &str,
        limit: usize,
        budget: &mut Budget,
    ) -> io::Result<Option<Record>> {
        budget.check()?;
        let Some(mut file) = parent.open_file(name)? else {
            return Ok(None);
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
    fn no_cutover(root: &HeldDir, budget: &Budget) -> io::Result<()> {
        budget.check()?;
        for name in ["format.json", "session-store"] {
            if root.entry(name)?.is_some() {
                return Err(unavailable());
            }
        }
        Ok(())
    }
    struct Inventory {
        records: BTreeMap<String, Record>,
        journal: Option<Identity>,
    }
    impl PartialEq for Inventory {
        fn eq(&self, other: &Self) -> bool {
            self.records == other.records && self.journal == other.journal
        }
    }
    fn inventory(dir: &HeldDir, budget: &mut Budget) -> io::Result<Inventory> {
        let mut records = BTreeMap::new();
        let mut journal = None;
        for name in budget.names(dir)? {
            budget.check()?;
            if name == ".rollup-transactions" {
                let bound = dir.child(&name)?.ok_or_else(unavailable)?;
                if !budget.names(&bound)?.is_empty() {
                    return Err(unavailable());
                }
                journal = Some(identity(bound.file())?);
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
        let anchor = open_root(expected, lease)?;
        no_cutover(&anchor, &budget)?;
        let records = anchor.child("recommendations")?.ok_or_else(unavailable)?;
        let records_id = identity(records.file())?;
        let first_report = read_leaf(&anchor, "brain-analysis.json", REPORT_BYTES, &mut budget)?;
        let first = inventory(&records, &mut budget)?;
        let mut typed = Vec::with_capacity(first.records.len());
        let mut pins = HashSet::new();
        for (name, leaf) in &first.records {
            budget.check()?;
            let rec: Recommendation = decode(&leaf.bytes, RECORD_BYTES)?;
            validate_recommendation(&rec).map_err(|_| unavailable())?;
            if rec.workspace_id != workspace_id || *name != recommendation_filename(&rec.id) {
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
            || read_leaf(&anchor, "brain-analysis.json", REPORT_BYTES, &mut budget)? != first_report
        {
            return Err(unavailable());
        }
        if anchor.entry("recommendations")? != Some(records_id) {
            return Err(unavailable());
        }
        no_cutover(&anchor, &budget)?;
        budget.check()?;
        lease.validate_directory(anchor.file())?;
        if identity(open_root(expected, lease)?.file())? != identity(anchor.file())? {
            return Err(unavailable());
        }
        budget.check()?;
        if fs::canonicalize(root)? != expected || !current() {
            return Err(unavailable());
        }
        budget.check()?;
        Ok((report, pins))
    }

    fn open_root(path: &Path, lease: &WorkspaceLease) -> io::Result<HeldDir> {
        let root = HeldDir::open(path)?;
        lease.validate_directory(root.file())?;
        Ok(root)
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
