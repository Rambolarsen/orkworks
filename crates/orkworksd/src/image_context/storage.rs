//! Private image storage and platform-specific cleanup.
use super::ValidatedImage;
use std::path::Path;
#[cfg(not(all(windows, target_arch = "x86_64")))]
use std::path::PathBuf;

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use windows::{prepare_cleanup, recover, supports_windows_images, ImageBundle};

#[cfg(unix)]
mod unix {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::{
        ffi::{CString, OsStr, OsString},
        fs::{self, File, OpenOptions},
        io::{Read, Write},
        os::unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
            io::{AsRawFd, FromRawFd},
        },
    };
    pub(super) fn component(name: &OsStr) -> std::io::Result<CString> {
        let bytes = name.as_bytes();
        if bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
            return Err(std::io::Error::other("Invalid image component"));
        }
        CString::new(bytes).map_err(|_| std::io::Error::other("Invalid image component"))
    }
    pub(super) struct Directory {
        pub(super) file: File,
        pub(super) path: PathBuf,
    }
    impl Directory {
        pub(super) fn verify(file: File, path: PathBuf) -> std::io::Result<Self> {
            let meta = file.metadata()?;
            // SAFETY: geteuid has no arguments or memory preconditions.
            if !meta.is_dir()
                || meta.mode() & 0o077 != 0
                || meta.uid() != unsafe { libc::geteuid() }
            {
                return Err(std::io::Error::other("Image directory is not private"));
            }
            Ok(Self { file, path })
        }
        fn root(root: &Path) -> std::io::Result<Self> {
            let path = root.join("session-images");
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&path)?;
            Self::verify(file, path)
        }
        pub(super) fn file(&self, name: &OsStr, flags: i32) -> std::io::Result<File> {
            let name = component(name)?;
            // SAFETY: retained directory fd and NUL-terminated single component;
            // on success ownership of the newly returned descriptor transfers to File.
            let fd = unsafe {
                libc::openat(
                    self.file.as_raw_fd(),
                    name.as_ptr(),
                    flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                    0o600,
                )
            };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let file = unsafe { File::from_raw_fd(fd) };
            if flags & libc::O_DIRECTORY == 0 && !file.metadata()?.is_file() {
                return Err(std::io::Error::other("Image entry is not a regular file"));
            }
            Ok(file)
        }
        pub(super) fn child(&self, name: &OsStr, create: bool) -> std::io::Result<Self> {
            if create {
                let component = component(name)?;
                // SAFETY: same component/retained-directory invariant as openat above.
                if unsafe { libc::mkdirat(self.file.as_raw_fd(), component.as_ptr(), 0o700) } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Self::verify(
                self.file(name, libc::O_RDONLY | libc::O_DIRECTORY)?,
                self.path.join(name),
            )
        }
        fn names(&self) -> std::io::Result<Vec<OsString>> {
            // SAFETY: dup creates an owned fd; fdopendir consumes it on success.
            let fd = unsafe { libc::dup(self.file.as_raw_fd()) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let stream = unsafe { libc::fdopendir(fd) };
            if stream.is_null() {
                let error = std::io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(error);
            }
            struct Stream(*mut libc::DIR);
            impl Drop for Stream {
                fn drop(&mut self) {
                    unsafe { libc::closedir(self.0) };
                }
            }
            let stream = Stream(stream);
            unsafe {
                libc::rewinddir(stream.0);
            }
            let mut names = Vec::new();
            loop {
                // SAFETY: stream remains alive; copy each entry before the next call.
                let entry = unsafe { libc::readdir(stream.0) };
                if entry.is_null() {
                    break;
                }
                let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
                if name != b"." && name != b".." {
                    names.push(OsString::from_vec(name.to_vec()));
                }
            }
            Ok(names)
        }
        pub(super) fn lock(&self) -> std::io::Result<File> {
            let file = self.file(OsStr::new(".lock"), libc::O_RDWR | libc::O_CREAT)?;
            fs2::FileExt::try_lock_exclusive(&file)?;
            Ok(file)
        }
        fn lock_bounded(&self) -> std::io::Result<File> {
            let file = self.file(OsStr::new(".lock"), libc::O_RDWR | libc::O_CREAT)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
            loop {
                match fs2::FileExt::try_lock_exclusive(&file) {
                    Ok(()) => return Ok(file),
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        fn remove(&self, name: &OsStr) -> std::io::Result<()> {
            let child = match self.child(name, false) {
                Ok(child) => child,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e),
            };
            let mut entries = child.names()?;
            // Keep the ownership marker until all files were removed successfully.
            entries.sort_by_key(|entry| entry == "owner.json");
            for entry in entries {
                let entry = component(&entry)?;
                // Unlink only the entry itself. Never follow or recurse into a child.
                if unsafe { libc::unlinkat(child.file.as_raw_fd(), entry.as_ptr(), 0) } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            let name = component(name)?;
            if unsafe { libc::unlinkat(self.file.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }
                < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            self.file.sync_all()
        }
    }
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Manifest {
        pub(super) owner: String,
        pub(super) session: String,
    }
    pub(crate) struct ImageBundle {
        root: Directory,
        name: OsString,
        paths: Vec<PathBuf>,
        accepted: bool,
        _lock: File,
    }
    impl ImageBundle {
        pub(crate) fn publish(
            root: &Path,
            id: &str,
            images: Vec<ValidatedImage>,
        ) -> std::io::Result<Self> {
            valid_id(id)?;
            let root = Directory::root(root)?;
            let lock = root.lock()?;
            let stage = OsString::from(format!(".staging-{}", uuid::Uuid::new_v4()));
            let directory = root.child(&stage, true)?;
            let mut bundle = Self {
                root,
                name: stage,
                paths: Vec::new(),
                accepted: false,
                _lock: lock,
            };
            let mut manifest = directory.file(
                OsStr::new("owner.json"),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            )?;
            serde_json::to_writer(
                &mut manifest,
                &Manifest {
                    owner: "orkworks-image-context-v1".into(),
                    session: id.into(),
                },
            )?;
            manifest.sync_all()?;
            for (index, image) in images.iter().enumerate() {
                let name = format!("{index}.{}", image.extension);
                let mut file = directory.file(
                    OsStr::new(&name),
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                )?;
                file.write_all(&image.bytes)?;
                file.sync_all()?;
                bundle.paths.push(bundle.root.path.join(id).join(name));
            }
            directory.file.sync_all()?;
            let from = component(&bundle.name)?;
            let to = component(OsStr::new(id))?;
            // The exclusive bundle lock serializes publication and recovery.
            if bundle.root.child(OsStr::new(id), false).is_ok() {
                return Err(std::io::Error::other("Image bundle already exists"));
            }
            if unsafe {
                libc::renameat(
                    bundle.root.file.as_raw_fd(),
                    from.as_ptr(),
                    bundle.root.file.as_raw_fd(),
                    to.as_ptr(),
                )
            } < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            bundle.name = OsString::from(id);
            bundle.root.file.sync_all()?;
            Ok(bundle)
        }
        pub(crate) fn append(
            root: &Path,
            id: &str,
            images: Vec<ValidatedImage>,
        ) -> std::io::Result<Vec<PathBuf>> {
            if !super::super::is_canonical_session_id(id) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Invalid image bundle owner",
                ));
            }
            if images.is_empty() || images.len() > super::super::MAX_IMAGES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Attach between one and eight images.",
                ));
            }
            let new_bytes: u64 = images.iter().map(|image| image.bytes.len() as u64).sum();
            let root = Directory::root(root)?;
            let lock = root.lock_bounded()?;
            match root.child(OsStr::new(id), false) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let stage = OsString::from(format!(".staging-{}", uuid::Uuid::new_v4()));
                    let directory = root.child(&stage, true)?;
                    let mut bundle = Self {
                        root,
                        name: stage,
                        paths: Vec::with_capacity(images.len()),
                        accepted: false,
                        _lock: lock,
                    };
                    let mut manifest = directory.file(
                        OsStr::new("owner.json"),
                        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                    )?;
                    serde_json::to_writer(
                        &mut manifest,
                        &Manifest {
                            owner: "orkworks-image-context-v1".into(),
                            session: id.into(),
                        },
                    )?;
                    manifest.sync_all()?;
                    for image in &images {
                        let name = format!(
                            "{}{}.{}",
                            super::super::LIVE_IMAGE_PREFIX,
                            uuid::Uuid::new_v4(),
                            image.extension
                        );
                        let mut file = directory.file(
                            OsStr::new(&name),
                            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                        )?;
                        file.write_all(&image.bytes)?;
                        file.sync_all()?;
                        bundle.paths.push(bundle.root.path.join(id).join(name));
                    }
                    directory.file.sync_all()?;
                    let from = component(&bundle.name)?;
                    let to = component(OsStr::new(id))?;
                    if unsafe {
                        libc::renameat(
                            bundle.root.file.as_raw_fd(),
                            from.as_ptr(),
                            bundle.root.file.as_raw_fd(),
                            to.as_ptr(),
                        )
                    } < 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    bundle.name = OsString::from(id);
                    bundle.root.file.sync_all()?;
                    bundle.accept();
                    Ok(bundle.paths.clone())
                }
                Err(error) => Err(error),
                Ok(directory) => {
                    let _lock = lock;
                    let marker = directory.file(OsStr::new("owner.json"), libc::O_RDONLY)?;
                    if marker.metadata()?.len() > 1024 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "Invalid image ownership manifest",
                        ));
                    }
                    let manifest: Manifest =
                        serde_json::from_reader(marker.take(1025)).map_err(|_| {
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "Invalid image ownership manifest",
                            )
                        })?;
                    if manifest.owner != "orkworks-image-context-v1" || manifest.session != id {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "Image bundle belongs to a different session",
                        ));
                    }
                    let mut existing_count = 0usize;
                    let mut existing_bytes = 0u64;
                    for entry in directory.names()? {
                        if entry == "owner.json" {
                            continue;
                        }
                        if !super::super::is_valid_bundle_image_name(&entry) {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "Unexpected entry in private image bundle",
                            ));
                        }
                        let file = directory.file(&entry, libc::O_RDONLY)?;
                        existing_count += 1;
                        existing_bytes = existing_bytes.saturating_add(file.metadata()?.len());
                    }
                    if existing_count + images.len() > super::super::MAX_SESSION_IMAGES
                        || existing_bytes.saturating_add(new_bytes)
                            > super::super::MAX_SESSION_IMAGE_BYTES
                    {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Session image limit reached (at most 64 images and 100 MiB per session).",
                        ));
                    }
                    let mut created: Vec<OsString> = Vec::with_capacity(images.len());
                    let mut paths: Vec<PathBuf> = Vec::with_capacity(images.len());
                    let write_result: std::io::Result<()> = (|| {
                        for image in &images {
                            let name = format!(
                                "{}{}.{}",
                                super::super::LIVE_IMAGE_PREFIX,
                                uuid::Uuid::new_v4(),
                                image.extension
                            );
                            let os_name = OsString::from(&name);
                            let mut file = directory
                                .file(&os_name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
                            created.push(os_name);
                            file.write_all(&image.bytes)?;
                            file.sync_all()?;
                            paths.push(root.path.join(id).join(name));
                        }
                        directory.file.sync_all()
                    })();
                    if let Err(error) = write_result {
                        for entry in &created {
                            if let Ok(name) = component(entry) {
                                unsafe {
                                    libc::unlinkat(directory.file.as_raw_fd(), name.as_ptr(), 0);
                                }
                            }
                        }
                        return Err(error);
                    }
                    Ok(paths)
                }
            }
        }
        pub(crate) fn paths(&self) -> &[PathBuf] {
            &self.paths
        }
        pub(crate) fn accept(&mut self) {
            self.accepted = true;
        }
    }
    impl Drop for ImageBundle {
        fn drop(&mut self) {
            if !self.accepted {
                if let Err(error) = self.root.remove(&self.name) {
                    tracing::warn!(%error,"Image bundle rollback deferred");
                }
            }
        }
    }
    fn valid_id(id: &str) -> std::io::Result<()> {
        uuid::Uuid::parse_str(id)
            .map(|_| ())
            .map_err(|_| std::io::Error::other("Invalid image bundle owner"))
    }
    pub(crate) struct ImageCleanup {
        root: Directory,
        name: OsString,
        _lock: File,
    }
    impl ImageCleanup {
        pub(crate) fn remove(&self) -> std::io::Result<()> {
            self.root.remove(&self.name)
        }
    }
    /// Reserve cleanup without blocking a caller that holds the workspace lock.
    /// The caller must retain this lease while deleting the owning metadata.
    pub(crate) fn prepare_cleanup(root: &Path, id: &str) -> std::io::Result<Option<ImageCleanup>> {
        valid_id(id)?;
        if !root.join("session-images").try_exists()? {
            return Ok(None);
        }
        let root = Directory::root(root)?;
        match root.child(OsStr::new(id), false) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        let lock = root.lock()?;
        Ok(Some(ImageCleanup {
            root,
            name: OsString::from(id),
            _lock: lock,
        }))
    }
    pub(crate) fn recover(
        root: &Path,
        metadata: &crate::metadata::MetadataStore,
    ) -> std::io::Result<()> {
        recover_with(root, |id| {
            let sessions = metadata.session_records_dir()?;
            let absent = |name: String| matches!(fs::symlink_metadata(sessions.join(name)), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
            Ok(!(absent(format!("{id}.json")) && absent(format!("{id}.json.corrupt"))))
        })
    }

    /// Removes bundles whose session is proven absent. An error from `exists`
    /// stops recovery, so an unavailable store never looks like a missing session.
    pub(crate) fn recover_with(
        root: &Path,
        mut exists: impl FnMut(&str) -> std::io::Result<bool>,
    ) -> std::io::Result<()> {
        if !root.join("session-images").try_exists()? {
            return Ok(());
        }
        let root = Directory::root(root)?;
        let _lock = root.lock()?;
        for name in root.names()? {
            let text = name.to_string_lossy();
            let staging = text.starts_with(".staging-");
            if !staging && valid_id(&text).is_err() {
                continue;
            }
            let directory = match root.child(&name, false) {
                Ok(directory) => directory,
                Err(_) => continue,
            };
            let file = match directory.file(OsStr::new("owner.json"), libc::O_RDONLY) {
                Ok(file) => file,
                Err(_) => continue,
            };
            if file.metadata()?.len() > 1024 {
                continue;
            }
            let manifest: Manifest = match serde_json::from_reader(file.take(1025)) {
                Ok(value) => value,
                Err(_) => continue,
            };
            if manifest.owner != "orkworks-image-context-v1"
                || valid_id(&manifest.session).is_err()
                || (!staging && manifest.session != text)
            {
                continue;
            }
            if !exists(&manifest.session)? {
                root.remove(&name)?;
            }
        }
        Ok(())
    }
}
#[cfg(unix)]
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) use unix::recover_with;
#[cfg(unix)]
pub(crate) use unix::{prepare_cleanup, recover, ImageBundle};
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
pub(crate) struct ImageBundle;
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
impl ImageBundle {
    pub(crate) fn publish(_: &Path, _: &str, _: Vec<ValidatedImage>) -> std::io::Result<Self> {
        Err(std::io::Error::other(
            "Private image storage is not qualified on this platform",
        ))
    }
    pub(crate) fn append(
        _: &Path,
        _: &str,
        _: Vec<ValidatedImage>,
    ) -> std::io::Result<Vec<PathBuf>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Private image storage is not qualified on this platform",
        ))
    }
    pub(crate) fn paths(&self) -> &[PathBuf] {
        &[]
    }
    pub(crate) fn accept(&mut self) {}
}
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
pub(crate) struct ImageCleanup;
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
impl ImageCleanup {
    pub(crate) fn remove(&self) -> std::io::Result<()> {
        Ok(())
    }
}
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
pub(crate) fn prepare_cleanup(_: &Path, id: &str) -> std::io::Result<Option<ImageCleanup>> {
    uuid::Uuid::parse_str(id)
        .map(|_| None)
        .map_err(|_| std::io::Error::other("Invalid image bundle owner"))
}
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
pub(crate) fn recover(_: &Path, _: &crate::metadata::MetadataStore) -> std::io::Result<()> {
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod sql_cleanup;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use sql_cleanup::{bind_sql_cleanup, ImageCleanupGuard, SqlImageCleanup};
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) struct SqlImageCleanup;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) struct ImageCleanupGuard;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn bind_sql_cleanup(
    _: &Path,
    _: &str,
    _: &crate::workspace_runtime::WorkspaceLease,
) -> std::io::Result<SqlImageCleanup> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "durable image cleanup is not qualified on this platform",
    ))
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl SqlImageCleanup {
    pub(crate) fn remove(&self) -> (std::io::Result<()>, Option<ImageCleanupGuard>) {
        (
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "durable image cleanup is not qualified on this platform",
            )),
            None,
        )
    }
}

#[cfg(all(test, not(any(target_os = "macos", target_os = "linux"))))]
mod sql_unsupported_tests {
    use super::*;
    #[test]
    fn sql_image_owner_unqualified_platform_fails_before_effects() {
        let root = tempfile::tempdir().unwrap();
        let lease = crate::workspace_runtime::WorkspaceLease::acquire(root.path()).unwrap();
        assert!(
            matches!(bind_sql_cleanup(root.path(),"11111111-1111-4111-8111-111111111111",&lease),Err(e) if e.kind()==std::io::ErrorKind::Unsupported)
        );
        assert!(!root.path().join("session-images").exists());
    }
}
