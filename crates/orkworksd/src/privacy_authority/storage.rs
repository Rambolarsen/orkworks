//! Exclusive, private owner for the authorization document and interruption
//! marker. The platform backend never reads backup or staging files as grants.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    time::Duration,
};

/// Overlapping permission checks each hold the lock briefly. Wait this long for
/// the other owner before refusing; a lock that stays held is still refused.
pub(super) const LOCK_WAIT: Duration = Duration::from_millis(100);

fn bounded(file: File, max: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((max + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(invalid("Privacy authority record exceeds its bound"));
    }
    Ok(bytes)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod platform {
    use super::*;
    use crate::repository_identity::platform::{
        open_directory_identity, OpenedDirectoryIdentity, RetainedRegistryLock,
    };
    use std::{
        fs::{self, OpenOptions},
        os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        path::PathBuf,
    };

    pub(crate) struct Owner {
        path: PathBuf,
        directory: OpenedDirectoryIdentity,
        lock: RetainedRegistryLock,
    }

    fn private(metadata: &fs::Metadata, directory: bool) -> io::Result<()> {
        // SAFETY: geteuid has no arguments or pointer requirements.
        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
            || (directory && !metadata.is_dir())
            || (!directory && (!metadata.is_file() || metadata.nlink() != 1))
        {
            return Err(invalid("Privacy authority entry is not private and owned"));
        }
        Ok(())
    }

    impl Owner {
        pub(crate) fn acquire(root: &Path) -> io::Result<Self> {
            Self::acquire_within(root, LOCK_WAIT)
        }

        pub(in crate::privacy_authority) fn acquire_within(
            root: &Path,
            wait: Duration,
        ) -> io::Result<Self> {
            let raw_parent = root
                .parent()
                .ok_or_else(|| invalid("Privacy root has no parent"))?;
            // On a fresh install `~/.orkworks` may not exist yet before the
            // first workspace is opened. Create only that single immediate
            // parent under an existing canonical grandparent, never traversing
            // a symlink at `raw_parent`.
            let parent = match fs::symlink_metadata(raw_parent) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() || !metadata.is_dir() {
                        return Err(invalid("Privacy authority parent is not a directory"));
                    }
                    fs::canonicalize(raw_parent)?
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let grandparent = fs::canonicalize(
                        raw_parent
                            .parent()
                            .ok_or_else(|| invalid("Privacy parent has no grandparent"))?,
                    )?;
                    let parent_name = raw_parent
                        .file_name()
                        .ok_or_else(|| invalid("Privacy parent has no name"))?;
                    let parent_path = grandparent.join(parent_name);
                    match fs::DirBuilder::new().mode(0o700).create(&parent_path) {
                        Ok(()) => crate::durable_file::sync_directory(&grandparent)?,
                        Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(create_err) => return Err(create_err),
                    }
                    let created_meta = fs::symlink_metadata(&parent_path)?;
                    if created_meta.file_type().is_symlink() || !created_meta.is_dir() {
                        return Err(invalid("Privacy authority parent is not a directory"));
                    }
                    fs::canonicalize(&parent_path)?
                }
                Err(error) => return Err(error),
            };
            let path = parent.join(
                root.file_name()
                    .ok_or_else(|| invalid("Privacy root has no name"))?,
            );
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => crate::durable_file::sync_directory(&parent)?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            private(&fs::symlink_metadata(&path)?, true)?;
            let directory = open_directory_identity(&path).map_err(io::Error::other)?;
            let lock_path = path.join(".lock");
            let lock = RetainedRegistryLock::acquire(&lock_path, wait).map_err(io::Error::other)?;
            let owner = Self {
                path,
                directory,
                lock,
            };
            owner.verify()?;
            Ok(owner)
        }

        fn verify(&self) -> io::Result<()> {
            self.directory
                .verify_handle_live()
                .map_err(io::Error::other)?;
            private(&fs::symlink_metadata(&self.path)?, true)?;
            let metadata = fs::symlink_metadata(self.path.join(".lock"))?;
            private(&metadata, false)?;
            if (metadata.dev(), metadata.ino()) != self.lock.device_and_inode() {
                return Err(invalid("Privacy authority lock was replaced"));
            }
            Ok(())
        }

        fn open(&self, name: &str) -> io::Result<Option<File>> {
            self.verify()?;
            let file = match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(self.path.join(name))
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            private(&file.metadata()?, false)?;
            Ok(Some(file))
        }

        pub(crate) fn read(&self, name: &str, max: usize) -> io::Result<Option<Vec<u8>>> {
            let result = self
                .open(name)?
                .map(|file| bounded(file, max))
                .transpose()?;
            self.verify()?;
            Ok(result)
        }

        pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
            let _ = self.open(name)?;
            let target = self.path.join(name);
            let staged = crate::metadata::atomic_write::stage_private(&target, bytes)?;
            self.verify()?;
            crate::metadata::atomic_write::publish(staged, &target, || {})?;
            self.verify()
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod platform {
    use super::*;
    use crate::windows_fs::{child, Anchor, PrivateAcl};
    use std::{ffi::OsStr, fs, io::Write, path::PathBuf, time::Instant};
    use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE};
    const READ: u32 = FILE_GENERIC_READ;
    const WRITE: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE;

    pub(crate) struct Owner {
        path: PathBuf,
        _anchor: Anchor,
        directory: File,
        acl: PrivateAcl,
        _lock: File,
    }

    fn private_child(
        parent: &File,
        name: &str,
        directory: bool,
        access: u32,
        acl: &PrivateAcl,
        create: bool,
    ) -> io::Result<File> {
        let file = child(
            parent,
            OsStr::new(name),
            directory,
            access,
            create.then_some(acl),
        )?;
        acl.verify(&file)?;
        Ok(file)
    }

    /// Only native lock contention is waited for. Any other error is final.
    fn lock_within(lock: &File, wait: Duration) -> io::Result<()> {
        let contended = fs2::lock_contended_error().raw_os_error();
        let deadline = Instant::now() + wait;
        loop {
            match fs2::FileExt::try_lock_exclusive(lock) {
                Err(error) if error.raw_os_error() == contended => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(error);
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(5)));
                }
                result => return result,
            }
        }
    }

    fn open_or_create(
        parent: &File,
        name: &str,
        directory: bool,
        acl: &PrivateAcl,
    ) -> io::Result<File> {
        match private_child(parent, name, directory, WRITE, acl, true) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                private_child(parent, name, directory, WRITE, acl, false)
            }
            result => result,
        }
    }

    impl Owner {
        pub(crate) fn acquire(root: &Path) -> io::Result<Self> {
            Self::acquire_within(root, LOCK_WAIT)
        }

        pub(in crate::privacy_authority) fn acquire_within(
            root: &Path,
            wait: Duration,
        ) -> io::Result<Self> {
            let parent = root
                .parent()
                .ok_or_else(|| invalid("Privacy root has no parent"))?;
            // On a fresh Windows install `%USERPROFILE%\.orkworks` may not
            // exist yet before a workspace is opened. Create only that single
            // immediate directory under an anchored NTFS grandparent without
            // following reparse points, then re-anchor `parent`.
            let anchor = match Anchor::open(parent) {
                Ok(anchor) => anchor,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let grandparent = parent
                        .parent()
                        .ok_or_else(|| invalid("Privacy parent has no grandparent"))?;
                    let parent_name = parent
                        .file_name()
                        .ok_or_else(|| invalid("Privacy parent has no name"))?;
                    let grandparent_anchor = Anchor::open(grandparent)?;
                    match crate::windows_fs::child_inherited(
                        grandparent_anchor.directory(),
                        parent_name,
                        true,
                        windows_sys::Win32::Storage::FileSystem::FILE_LIST_DIRECTORY
                            | windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES
                            | windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE,
                        true,
                        windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ
                            | windows_sys::Win32::Storage::FileSystem::FILE_SHARE_WRITE,
                    ) {
                        Ok(_created) => {}
                        Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(create_err) => return Err(create_err),
                    }
                    Anchor::open(parent)?
                }
                Err(error) => return Err(error),
            };
            let acl = PrivateAcl::current_user()?;
            let name = root
                .file_name()
                .and_then(OsStr::to_str)
                .ok_or_else(|| invalid("Privacy root has no name"))?;
            // The native children retain handles without delete sharing, pinning
            // the private directory and lock across publication/admission.
            let directory = open_or_create(anchor.directory(), name, true, &acl)?;
            let lock = open_or_create(&directory, ".lock", false, &acl)?;
            lock_within(&lock, wait)?;
            Ok(Self {
                path: root.to_path_buf(),
                _anchor: anchor,
                directory,
                acl,
                _lock: lock,
            })
        }

        fn open(&self, name: &str) -> io::Result<Option<File>> {
            match private_child(&self.directory, name, false, READ, &self.acl, false) {
                Ok(file) => Ok(Some(file)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            }
        }

        pub(crate) fn read(&self, name: &str, max: usize) -> io::Result<Option<Vec<u8>>> {
            self.open(name)?.map(|file| bounded(file, max)).transpose()
        }

        pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
            let _ = self.open(name)?;
            let stage = format!(".stage-{}", uuid::Uuid::new_v4());
            let mut file = private_child(&self.directory, &stage, false, WRITE, &self.acl, true)?;
            let staged = self.path.join(stage);
            let result = (|| {
                file.write_all(bytes)?;
                file.sync_all()?;
                drop(file);
                // The existing write-through replacement primitive provides
                // the Windows durable publication boundary.
                crate::durable_file::replace(&staged, &self.path.join(name))
            })();
            if result.is_err() {
                let _ = fs::remove_file(staged);
            }
            result
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    all(windows, target_arch = "x86_64")
)))]
mod platform {
    use super::*;
    pub(crate) struct Owner;
    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Privacy authority storage unsupported",
        )
    }
    impl Owner {
        pub(crate) fn acquire(root: &Path) -> io::Result<Self> {
            Self::acquire_within(root, LOCK_WAIT)
        }
        pub(in crate::privacy_authority) fn acquire_within(
            _: &Path,
            _: Duration,
        ) -> io::Result<Self> {
            Err(unsupported())
        }
        pub(crate) fn read(&self, _: &str, _: usize) -> io::Result<Option<Vec<u8>>> {
            Err(unsupported())
        }
        pub(crate) fn write(&self, _: &str, _: &[u8]) -> io::Result<()> {
            Err(unsupported())
        }
    }
}
pub(super) use platform::Owner;
