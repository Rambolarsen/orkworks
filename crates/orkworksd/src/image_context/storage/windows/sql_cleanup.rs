//! Private SQL cleanup keeps the image owner's lock through durable progress.
use super::*;
use crate::{held_dir::HeldDir, workspace_runtime::WorkspaceLease};

pub(crate) struct ImageCleanupGuard {
    _lock: File,
}
pub(crate) struct SqlImageCleanup(Binding);

enum Binding {
    NotApplicable,
    /// The volume cannot hold private images, so there are none.
    Ineligible(WorkspaceIdentity),
    Bound {
        path: PathBuf,
        workspace: HeldDir,
        store: Option<Root>,
        bundle: Option<(u32, u64)>,
        name: String,
        session: String,
    },
}

pub(crate) fn bind_sql_cleanup(
    path: &Path,
    session: &str,
    lease: &WorkspaceLease,
) -> io::Result<SqlImageCleanup> {
    // Published image owners are generated UUIDs; never resolve another ID.
    let Ok(id) = uuid::Uuid::parse_str(session) else {
        return Ok(SqlImageCleanup(Binding::NotApplicable));
    };
    let name = id.to_string();
    let workspace = HeldDir::open(path)?;
    lease.validate_directory(workspace.file())?;
    let store = match Root::open_for(path, WRITE, false) {
        Ok(store) => {
            lease.validate_directory(store.metadata.directory())?;
            Some(store)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            let metadata = WorkspaceIdentity::resolve(path)?;
            // Refuses a store that is there but is not private.
            verify_store_absent(&metadata).map_err(|_| error)?;
            return Ok(SqlImageCleanup(Binding::Ineligible(metadata)));
        }
    };
    let bundle = match &store {
        Some(store) => open_bundle(store, &name)?,
        None => None,
    };
    Ok(SqlImageCleanup(Binding::Bound {
        path: path.into(),
        workspace,
        bundle: bundle.as_ref().map(file_identity).transpose()?,
        store,
        name,
        session: session.into(),
    }))
}

fn open_bundle(store: &Root, name: &str) -> io::Result<Option<File>> {
    optional_child(store.bundle(OsStr::new(name), false))
}

impl SqlImageCleanup {
    pub(crate) fn remove(&self) -> (io::Result<()>, Option<ImageCleanupGuard>) {
        self.remove_with(File::sync_all)
    }

    fn remove_with(
        &self,
        sync: impl Fn(&File) -> io::Result<()>,
    ) -> (io::Result<()>, Option<ImageCleanupGuard>) {
        let (path, workspace, store, bundle, name, session) = match &self.0 {
            Binding::NotApplicable => return (Ok(()), None),
            Binding::Ineligible(metadata) => return (verify_store_absent(metadata), None),
            Binding::Bound {
                path,
                workspace,
                store,
                bundle,
                name,
                session,
            } => (path, workspace, store, bundle, name, session),
        };
        // An absent store still needs the lock that publishing takes. A store
        // that appeared since the capture is not adopted.
        let created;
        let store = match store {
            Some(store) => store,
            None => {
                created = match create_store(path, workspace) {
                    Ok(store) => store,
                    Err(error) => return (Err(error), None),
                };
                &created
            }
        };
        let lock = match store.lock() {
            Ok(lock) => ImageCleanupGuard { _lock: lock },
            Err(error) => return (Err(error), None),
        };
        let result = (|| {
            let mut directory = open_bundle(store, name)?;
            if directory.as_ref().map(file_identity).transpose()? != *bundle {
                return Err(invalid(
                    "Image bundle was added, replaced or moved after capture",
                ));
            }
            remove_bundle(store, name, &mut directory, |owner| {
                requested(owner, session)
            })?;
            // Always repeat both syncs, including for what was already absent.
            sync(&store.directory)?;
            sync(workspace.file())
        })();
        (result, Some(lock))
    }
}

fn create_store(path: &Path, workspace: &HeldDir) -> io::Result<Root> {
    let metadata = Anchor::open(path)?;
    let identity = crate::held_dir::identity;
    if identity(metadata.directory())? != identity(workspace.file())? {
        return Err(invalid("Workspace directory changed after capture"));
    }
    let acl = PrivateAcl::current_user()?;
    let name = OsStr::new(DIRECTORY);
    let directory = private_child(metadata.directory(), name, true, WRITE, &acl, true)?;
    Ok(Root {
        directory,
        metadata,
        acl,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    fn workspace() -> (tempfile::TempDir, WorkspaceLease) {
        let root = tempfile::tempdir().unwrap();
        let lease = WorkspaceLease::acquire(root.path()).unwrap();
        (root, lease)
    }

    fn try_publish(root: &Path, id: &str) -> io::Result<()> {
        let image = ValidatedImage {
            bytes: b"payload".to_vec(),
            extension: "png",
        };
        ImageBundle::publish(root, id, vec![image]).map(|mut bundle| bundle.accept())
    }

    fn bundle(root: &Path, id: &str) -> PathBuf {
        root.join(DIRECTORY).join(id)
    }

    #[test]
    fn removes_one_bundle_and_can_repeat() {
        let (root, lease) = workspace();
        try_publish(root.path(), ID).unwrap();
        try_publish(root.path(), OTHER).unwrap();
        for _ in 0..2 {
            let cleanup = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
            let (result, guard) = cleanup.remove();
            result.unwrap();
            assert!(guard.is_some());
            assert!(!bundle(root.path(), ID).exists());
        }
        assert!(bundle(root.path(), OTHER).join("0.png").exists());
    }

    #[test]
    fn a_failed_flush_is_an_error_and_is_repeated() {
        for fail_at in [1, 2] {
            let (root, lease) = workspace();
            try_publish(root.path(), ID).unwrap();
            let calls = Cell::new(0);
            let flush = |file: &File| {
                calls.set(calls.get() + 1);
                if calls.get() == fail_at {
                    return Err(io::Error::other("injected flush failure"));
                }
                file.sync_all()
            };
            let cleanup = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
            assert!(cleanup.remove_with(flush).0.is_err());
            calls.set(2);
            let retry = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
            retry.remove_with(flush).0.unwrap();
            assert_eq!(calls.get(), 4);
        }
    }

    #[test]
    fn a_bundle_published_after_capture_is_kept() {
        for store_exists in [false, true] {
            let (root, lease) = workspace();
            if store_exists {
                try_publish(root.path(), OTHER).unwrap();
            }
            let cleanup = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
            try_publish(root.path(), ID).unwrap();
            assert!(cleanup.remove().0.is_err());
            assert!(bundle(root.path(), ID).join("0.png").exists());
        }
    }

    #[test]
    fn a_replaced_bundle_is_kept() {
        let (root, lease) = workspace();
        try_publish(root.path(), ID).unwrap();
        let cleanup = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
        fs::rename(bundle(root.path(), ID), root.path().join("moved")).unwrap();
        try_publish(root.path(), ID).unwrap();
        assert!(cleanup.remove().0.is_err());
        assert!(bundle(root.path(), ID).join("0.png").exists());
        assert!(root.path().join("moved").join("0.png").exists());
    }

    #[test]
    fn nothing_is_published_until_the_guard_goes() {
        let (root, lease) = workspace();
        let cleanup = bind_sql_cleanup(root.path(), ID, &lease).unwrap();
        let (result, guard) = cleanup.remove();
        result.unwrap();
        assert!(try_publish(root.path(), ID).is_err());
        drop(guard);
        try_publish(root.path(), ID).unwrap();
    }

    #[test]
    fn a_foreign_lease_or_a_store_that_is_not_private_is_refused() {
        let (root, lease) = workspace();
        let (other, _other_lease) = workspace();
        assert!(bind_sql_cleanup(other.path(), ID, &lease).is_err());
        fs::create_dir(root.path().join(DIRECTORY)).unwrap();
        assert!(bind_sql_cleanup(root.path(), ID, &lease).is_err());
        for id in ["ordinary-id", "../escape"] {
            let cleanup = bind_sql_cleanup(root.path(), id, &lease).unwrap();
            cleanup.remove().0.unwrap();
        }
    }
}
