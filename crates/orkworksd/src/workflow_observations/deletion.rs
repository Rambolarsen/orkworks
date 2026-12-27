//! Durable deletion through the original workflow store and revocation owner.

use super::*;
use crate::held_dir::{identity, HeldDir, Identity};

const DIRECTORY: &str = "workflow-observations";

pub(super) struct Anchor {
    root: HeldDir,
    directory: Arc<HeldDir>,
}
impl Anchor {
    pub(super) fn checked_directory(
        &self,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> std::io::Result<Arc<HeldDir>> {
        lease.validate_directory(self.root.file())?;
        let original = identity(self.directory.file())?;
        if self.root.entry(DIRECTORY)? != Some(original) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "original workflow directory replaced",
            ));
        }
        Ok(self.directory.clone())
    }

    pub(super) fn physical_identity(&self) -> std::io::Result<(Identity, Identity)> {
        Ok((
            identity(self.root.file())?,
            identity(self.directory.file())?,
        ))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[allow(dead_code)] // Source-only ordinary domain prerequisite.
    pub(super) fn checked_current_directory(
        &self,
        canonical_root: &std::path::Path,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> std::io::Result<std::fs::File> {
        let current = Self::open(canonical_root)?;
        if self.physical_identity()? != current.physical_identity()? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "original workflow root or directory replaced",
            ));
        }
        self.checked_directory(lease)?.file().try_clone()
    }

    /// Return the original root only after checking the current physical
    /// root/child and exact lease. Callers still recheck after their effect.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn checked_current_root(
        &self,
        canonical_root: &std::path::Path,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> std::io::Result<std::fs::File> {
        self.checked_current_directory(canonical_root, lease)?;
        self.root.file().try_clone()
    }

    // Retain original directories for the shared store lifetime, even if their
    // paths are renamed/replaced. An error disables only this new durable path.
    pub(super) fn open(root: &std::path::Path) -> std::io::Result<Self> {
        Self::from_pinned_root(HeldDir::open(root)?)
    }

    pub(super) fn from_pinned_root(root: HeldDir) -> std::io::Result<Self> {
        let directory = root
            .child(DIRECTORY)?
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        Ok(Self {
            root,
            directory: Arc::new(directory),
        })
    }
}

impl WorkflowObservationStore {
    /// Blocking-only; revoke under the shared mutex and sync before forgetting.
    #[cfg(test)]
    pub(crate) fn delete_session_observations_durable(&self, id: &str) -> std::io::Result<()> {
        self.delete_session_observations_with(id, std::fs::File::sync_all)
    }
    #[cfg(test)]
    fn delete_session_observations_with(
        &self,
        id: &str,
        sync: impl Fn(&std::fs::File) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let _operation = self.owner.legacy()?;
        self.delete_captured(id, sync)
    }
    pub(super) fn delete_admitted(&self, id: &str) -> std::io::Result<()> {
        self.delete_captured(id, std::fs::File::sync_all)
    }
    fn delete_captured(
        &self,
        id: &str,
        sync: impl Fn(&std::fs::File) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid workflow cleanup identity",
            ));
        }
        let mut inner = self.inner.lock().unwrap();
        revoke_session(&mut inner, id);
        let anchor = self
            .cleanup_anchor
            .as_ref()
            .as_ref()
            .map_err(|error| std::io::Error::new(error.kind(), error.to_string()))?;
        let dir = &anchor.directory;
        let name = format!("{id}.ndjson");
        // Never resolve an impossible exact basename or a truncated alias.
        if name.len() <= dir.name_limit()? {
            dir.remove(&name)?;
        }
        // Retries repeat sync even if a previous unlink already succeeded.
        sync(dir.file())?;
        sync(anchor.root.file())?;
        forget_session(&mut inner, id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    fn seeded() -> (tempfile::TempDir, WorkflowObservationStore, CapturedWriter) {
        let root = tempfile::tempdir().unwrap();
        let store = WorkflowObservationStore::open(root.path().into()).unwrap();
        let writer = store.capture_writer("s".into(), "created".into());
        store
            .record_observation(
                "s",
                ObservationOrigin::Agent,
                "key",
                ObservationCandidate {
                    kind: ObservationKind::Obstacle,
                    description: "blocked".into(),
                    evidence: "failure".into(),
                    problem_area: None,
                    reported_impact: Impact::Low,
                    confidence: None,
                },
            )
            .unwrap();
        (root, store, writer)
    }
    #[test]
    fn durable_delete_retries_sync_after_unlink_and_retains_cache_until_success() {
        for fail_at in [1, 2] {
            let (_root, store, writer) = seeded();
            let calls = std::cell::Cell::new(0);
            assert!(store
                .delete_session_observations_with("s", |file| {
                    calls.set(calls.get() + 1);
                    if calls.get() == fail_at {
                        Err(std::io::Error::other("injected sync failure"))
                    } else {
                        file.sync_all()
                    }
                })
                .is_err());
            assert!(!store.segment_path("s").exists());
            assert_eq!(store.session_observation_count("s").unwrap(), 1);
            assert!(!writer.record_batch(&FileClaim::new(), 2, vec![]).is_ok());
            calls.set(0);
            store
                .delete_session_observations_with("s", |file| {
                    calls.set(calls.get() + 1);
                    file.sync_all()
                })
                .unwrap();
            assert_eq!(calls.get(), 2);
            assert_eq!(store.session_observation_count("s").unwrap(), 0);
            let inner = store.inner.lock().unwrap();
            assert!(inner.idempotency.is_empty());
            assert_eq!(inner.last_issued_sequence, 1);
        }
    }
    #[test]
    fn durable_delete_failed_unlink_revokes_permits_without_clearing_cache() {
        let (_root, store, writer) = seeded();
        fs::remove_file(store.segment_path("s")).unwrap();
        fs::create_dir(store.segment_path("s")).unwrap();
        assert!(store.delete_session_observations_durable("s").is_err());
        assert_eq!(store.session_observation_count("s").unwrap(), 1);
        assert!(!writer.record_batch(&FileClaim::new(), 2, vec![]).is_ok());
        fs::remove_dir(store.segment_path("s")).unwrap();
        store.delete_session_observations_durable("s").unwrap();
        assert_eq!(store.session_observation_count("s").unwrap(), 0);
    }
    #[test]
    fn durable_delete_rejects_invalid_identity_before_revocation_or_path_resolution() {
        let (_root, store, writer) = seeded();
        for id in ["", "../s", "s/other", "s\0x", &"x".repeat(257)] {
            assert_eq!(
                store
                    .delete_session_observations_durable(id)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        assert!(writer.record_batch(&FileClaim::new(), 2, vec![]).is_ok());
        assert_eq!(store.session_observation_count("s").unwrap(), 1);
    }
    #[cfg(unix)]
    #[test]
    fn legacy_directory_link_refuses_and_original_root_anchor_stays_nonfollowing() {
        for root_link in [true, false] {
            let outer = tempfile::tempdir().unwrap();
            let actual = outer.path().join("actual");
            fs::create_dir(&actual).unwrap();
            let root = outer.path().join("workspace");
            if root_link {
                std::os::unix::fs::symlink(&actual, &root).unwrap();
            } else {
                fs::create_dir(&root).unwrap();
                std::os::unix::fs::symlink(&actual, root.join("workflow-observations")).unwrap();
            }
            if !root_link {
                // The accepted SQL-tag refusal floor cannot inspect through a
                // workflow-directory link. It refuses before any legacy effect.
                fs::write(actual.join("s.ndjson"), b"keep").unwrap();
                assert!(WorkflowObservationStore::open(root).is_err());
                assert_eq!(fs::read(actual.join("s.ndjson")).unwrap(), b"keep");
                continue;
            }
            let store = WorkflowObservationStore::open(root).unwrap();
            fs::write(store.segment_path("s"), b"keep").unwrap();
            let writer = store.capture_writer("s".into(), "creation".into());
            assert!(store.delete_session_observations_durable("s").is_err());
            assert_eq!(fs::read(store.segment_path("s")).unwrap(), b"keep");
            assert!(writer.record_batch(&FileClaim::new(), 1, vec![]).is_err());
            // No new durable fallback was introduced; legacy's explicit API is unchanged.
            store.delete_session_observations("s").unwrap();
            assert!(!store.segment_path("s").exists());
        }
    }
    #[test]
    fn durable_delete_never_targets_replacement_workflow_directory() {
        let (root, store, _writer) = seeded();
        let original = root.path().join("original-workflow");
        fs::rename(store.dir.as_ref(), &original).unwrap();
        fs::create_dir(store.dir.as_ref()).unwrap();
        fs::write(store.segment_path("s"), b"replacement").unwrap();
        store.delete_session_observations_durable("s").unwrap();
        assert_eq!(fs::read(store.segment_path("s")).unwrap(), b"replacement");
        assert!(!original.join("s.ndjson").exists());
    }
    #[cfg(unix)]
    #[test]
    fn durable_delete_never_targets_replacement_workspace_root() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("workspace");
        let store = WorkflowObservationStore::open(root.clone()).unwrap();
        fs::write(store.segment_path("s"), b"original").unwrap();
        let original = outer.path().join("original-workspace");
        fs::rename(&root, &original).unwrap();
        fs::create_dir_all(root.join("workflow-observations")).unwrap();
        fs::write(store.segment_path("s"), b"replacement").unwrap();
        store.delete_session_observations_durable("s").unwrap();
        assert_eq!(fs::read(store.segment_path("s")).unwrap(), b"replacement");
        assert!(!original.join("workflow-observations/s.ndjson").exists());
    }
    #[test]
    fn durable_delete_handles_maximum_ids_and_absent_directory_without_aliasing() {
        let root = tempfile::tempdir().unwrap();
        let store = WorkflowObservationStore::open(root.path().into()).unwrap();
        for length in [248, 256] {
            let id = "x".repeat(length);
            let alias = store.segment_path(&"x".repeat(240));
            fs::write(&alias, b"keep").unwrap();
            if length == 248 {
                fs::write(store.segment_path(&id), b"remove").unwrap();
            }
            store.delete_session_observations_durable(&id).unwrap();
            assert_eq!(fs::read(&alias).unwrap(), b"keep");
        }
        fs::remove_dir_all(store.dir.as_ref()).unwrap();
        store.delete_session_observations_durable("s").unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn durable_delete_ignores_replacement_directory_and_unlinks_segment_symlink_only() {
        let (_root, store, writer) = seeded();
        let foreign = tempfile::tempdir().unwrap();
        fs::write(foreign.path().join("s.ndjson"), b"keep").unwrap();
        fs::remove_dir_all(store.dir.as_ref()).unwrap();
        std::os::unix::fs::symlink(foreign.path(), store.dir.as_ref()).unwrap();
        store.delete_session_observations_durable("s").unwrap();
        assert!(!writer.record_batch(&FileClaim::new(), 2, vec![]).is_ok());
        assert_eq!(fs::read(foreign.path().join("s.ndjson")).unwrap(), b"keep");
        fs::remove_file(store.dir.as_ref()).unwrap();
        fs::create_dir(store.dir.as_ref()).unwrap();
        let store = WorkflowObservationStore::open(_root.path().into()).unwrap();
        std::os::unix::fs::symlink(foreign.path().join("s.ndjson"), store.segment_path("s"))
            .unwrap();
        store.delete_session_observations_durable("s").unwrap();
        assert_eq!(fs::read(foreign.path().join("s.ndjson")).unwrap(), b"keep");
    }
}
