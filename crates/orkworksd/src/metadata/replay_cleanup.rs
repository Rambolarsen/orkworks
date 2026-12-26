//! Narrow durable replay owner; no metadata/organization deletion authority.
#![cfg_attr(not(test), allow(dead_code))]
use super::*;
use crate::held_dir::HeldDir;

pub(crate) struct ReplayCleanup {
    root: PathBuf,
    id: String,
    checkpoints: Arc<Mutex<HashMap<String, SummaryCheckpointCacheEntry>>>,
}
impl MetadataStore {
    // Memory only: safe to capture under application ownership guards.
    pub(crate) fn capture_replay_cleanup(&self, id: &str) -> std::io::Result<ReplayCleanup> {
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid replay identity",
            ));
        }
        Ok(ReplayCleanup {
            root: self.root.clone(),
            id: id.into(),
            checkpoints: self.summary_checkpoints.clone(),
        })
    }
}
pub(crate) struct AnchoredReplayCleanup {
    root: HeldDir,
    events: Option<HeldDir>,
    id: String,
    checkpoints: Arc<Mutex<HashMap<String, SummaryCheckpointCacheEntry>>>,
}
impl ReplayCleanup {
    // Blocking-only, read-only binding outside all application guards.
    pub(crate) fn bind(
        self,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> std::io::Result<AnchoredReplayCleanup> {
        let root = HeldDir::open(&self.root)?;
        lease.validate_directory(root.file())?;
        let events = root.child("events")?;
        Ok(AnchoredReplayCleanup {
            root,
            events,
            id: self.id,
            checkpoints: self.checkpoints,
        })
    }
}
impl AnchoredReplayCleanup {
    pub(crate) fn remove(&self) -> std::io::Result<()> {
        self.remove_with(std::fs::File::sync_all)
    }
    fn remove_with(
        &self,
        sync: impl Fn(&std::fs::File) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if let Some(events) = &self.events {
            // Reject unknown limits before effects. Never ask a filesystem to
            // resolve an overlong basename: some profiles may truncate it.
            let limit = events.name_limit()?;
            for suffix in ["ndjson", "terminal", "terminal-size"] {
                let name = format!("{}.{suffix}", self.id);
                // No directory entry can have this exact basename. Preserve
                // the full SQL ID and do not resolve a truncated alias.
                if name.len() <= limit {
                    events.remove(&name)?;
                }
            }
            // Always repeat sync, including retries whose previous unlink
            // succeeded but sync failed. Only then may SQL record progress.
            sync(events.file())?;
        } else if self.root.entry("events")?.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "events directory appeared after replay capture",
            ));
        }
        sync(self.root.file())?;

        self.checkpoints.lock().unwrap().remove(&self.id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_cleanup_retries_directory_sync_even_after_files_are_absent() {
        for fail_at in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            fs::create_dir_all(store.events_dir()).unwrap();
            for ext in ["ndjson", "terminal", "terminal-size"] {
                fs::write(store.events_dir().join(format!("s.{ext}")), b"payload").unwrap();
            }
            store.summary_checkpoints.lock().unwrap().insert(
                "s".into(),
                SummaryCheckpointCacheEntry {
                    stamp: None,
                    latest: Some("retained".into()),
                },
            );
            let cleanup = bind(&store, "s").unwrap();
            let calls = std::cell::Cell::new(0);
            assert!(cleanup
                .remove_with(|file| {
                    calls.set(calls.get() + 1);
                    if calls.get() == fail_at {
                        Err(std::io::Error::other("sync failed"))
                    } else {
                        file.sync_all()
                    }
                })
                .is_err());
            assert!(!store.events_dir().join("s.terminal").exists());
            assert!(store.summary_checkpoints.lock().unwrap().contains_key("s"));
            calls.set(0);
            cleanup
                .remove_with(|file| {
                    calls.set(calls.get() + 1);
                    file.sync_all()
                })
                .unwrap();
            assert_eq!(calls.get(), 2);
            assert!(!store.summary_checkpoints.lock().unwrap().contains_key("s"));
        }
    }
}

#[cfg(all(test, unix))]
mod boundary_tests {
    use super::*;
    #[test]
    fn replay_cleanup_rejects_a_linked_parent_and_never_follows_a_leaf() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(root.path());
        fs::write(other.path().join("s.terminal"), b"foreign").unwrap();
        std::os::unix::fs::symlink(other.path(), store.events_dir()).unwrap();
        assert!(bind(&store, "s").is_err());
        assert_eq!(
            fs::read(other.path().join("s.terminal")).unwrap(),
            b"foreign"
        );
        fs::remove_file(store.events_dir()).unwrap();
        fs::create_dir(store.events_dir()).unwrap();
        std::os::unix::fs::symlink(
            other.path().join("s.terminal"),
            store.events_dir().join("s.terminal"),
        )
        .unwrap();
        bind(&store, "s").unwrap().remove().unwrap();
        assert_eq!(
            fs::read(other.path().join("s.terminal")).unwrap(),
            b"foreign"
        );
    }
}
#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn replay_cleanup_rejects_invalid_ids_and_handles_absence() {
        let root = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(root.path());
        let cleanup = bind(&store, "s").unwrap();
        cleanup.remove().unwrap();
        fs::create_dir(store.events_dir()).unwrap();
        assert_eq!(
            cleanup.remove().unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        for id in ["", "../s", "s/other", "s\0x"] {
            assert!(store.capture_replay_cleanup(id).is_err());
        }
    }
    #[test]
    fn replay_cleanup_accepts_maximum_identity_when_optional_basenames_exceed_name_max() {
        for length in [243, 256] {
            let root = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(root.path());
            fs::create_dir(store.events_dir()).unwrap();
            let id = "x".repeat(length);
            for ext in ["ndjson", "terminal", "terminal-size"] {
                match fs::write(store.events_dir().join(format!("{id}.{ext}")), b"payload") {
                    Ok(()) => {}
                    // Too long a name for this filesystem.
                    Err(_) if id.len() + 1 + ext.len() > 255 => {}
                    Err(e) => panic!("payload setup failed: {e}"),
                }
            }
            bind(&store, &id).unwrap().remove().unwrap();
            assert!(fs::read_dir(store.events_dir()).unwrap().next().is_none());
        }
    }
}

#[cfg(test)]
fn bind(store: &MetadataStore, id: &str) -> std::io::Result<AnchoredReplayCleanup> {
    let lease = crate::workspace_runtime::WorkspaceLease::acquire(&store.root)?;
    store.capture_replay_cleanup(id)?.bind(&lease)
}
